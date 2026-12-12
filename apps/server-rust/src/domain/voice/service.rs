use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::actions::{ActionDispatcher, spoken_error_for_action};
use crate::domain::voice::engine::{
    ActivationPolicy, AudioFormat, AudioFrame, AudioSource, ManagedModelRecord,
    ModelLifecycleStatus, ModelManager, ModelManifest, ModelStorageSummary, ProviderCapabilities,
    ProviderCategory, ProviderHealth, ProviderLifecycleState, SessionCloseReason,
    SessionTransitionError, SynthesisRequest, SynthesisResult, TranscriptionRequest, TtsProvider,
    VoiceError, VoiceProviderRegistry, VoiceSessionOrchestrator, VoiceSessionSnapshot,
    VoiceSessionState,
};
use crate::domain::voice::kws_native::NativeAcousticKwsDetector;
use crate::domain::voice::models::{
    list_voice_models_with_runtime, models_root_dir, piper_models_dir, whisper_models_dir,
};
use crate::domain::voice::ports::{
    LocalTtsSynthesizer, RawTeamspeakVoicePacket, SpeechRecognizer, TtsSynthesisRequest,
    TtsSynthesisResult, VOICE_SAMPLE_RATE_HZ, VoiceAudioDecoder, VoicePcmFrame, VoiceProvider,
};
use crate::domain::voice::streamforge_adapter::{
    StreamforgeVoiceAudioDecoder, is_bot_speaking, play_tts_wav_to_teamspeak,
};
use crate::domain::voice::trigger_engine::{
    TriggerEngine, TriggerEvaluationContext, TriggerMatch, TriggerRejection,
};
use crate::domain::voice::tts::LocalTtsService;
use crate::domain::voice::tts_commercial::{
    CommercialTtsAdapter, CommercialTtsConfig, CommercialTtsKind,
};
use crate::domain::voice::vad::EarshotVadSegmenter;
use crate::domain::voice::vosk::{VoskRecognizer, VoskSttProvider, build_restricted_grammar};
use crate::domain::voice::wake_word::{VoskWakeWordDetector, WakeWordState};
use crate::domain::voice::whisper::{
    DEFAULT_WHISPER_MODEL, DEFAULT_WHISPER_TIMEOUT_MS, WhisperRecognizer, WhisperSttProvider,
};
use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::voice_triggers::{
    NewVoiceHistoryEntry, VoiceActionParameters, VoiceHistoryStatus, VoiceMatchType,
    VoiceRecognitionMode, VoiceSettings, VoiceTriggersRepository,
};
use crate::shared::error::{AppError, AppResult};

/// Spoken prompt played in `TeamSpeak` via local offline TTS when the wake word is detected.
pub const WAKE_WORD_PROMPT_TEXT: &str = "Como posso ajudar?";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceRecognitionStatus {
    pub state: String,
    pub detail: String,
    pub last_recognized_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatchedTriggerSummary {
    pub id: String,
    pub name: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSimulationResult {
    pub recognized: bool,
    pub matched_trigger: Option<MatchedTriggerSummary>,
    pub phrase_matched: Option<String>,
    pub parameters: VoiceActionParameters,
    pub confidence: f64,
    pub response_tts: Option<String>,
    pub message: String,
}

/// Outcome of feeding a 16 kHz mono PCM frame through VAD -> Wake Word -> Vosk -> `TriggerEngine`.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveVoiceOutcome {
    Buffering,
    WakeWordDetected { confidence: f64 },
    Matched(Box<TriggerMatch>),
    SpeakFallback { text: String },
    Rejected(TriggerRejection),
}

struct LocalTtsProviderAdapter {
    provider_id: &'static str,
    display_name: &'static str,
    supports_custom_models: bool,
    tts: Arc<dyn LocalTtsSynthesizer>,
}

impl TtsProvider for LocalTtsProviderAdapter {
    fn id(&self) -> &'static str {
        self.provider_id
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: self.supports_custom_models,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned(), "en".to_owned()],
            sample_rates_hz: vec![22_050],
        }
    }

    fn health(&self) -> ProviderHealth {
        let probe = self
            .tts
            .probe_providers()
            .into_iter()
            .find(|p| p.id == self.provider_id);
        let (available, latency_ms, error) = probe.map_or((false, None, None), |p| {
            (p.available, p.latency_ms, p.error)
        });
        ProviderHealth {
            provider_id: self.provider_id.to_owned(),
            display_name: self.display_name.to_owned(),
            category: ProviderCategory::Tts,
            state: if available {
                ProviderLifecycleState::Operational
            } else {
                ProviderLifecycleState::Unavailable
            },
            capabilities: self.capabilities(),
            latency_ms,
            detail: None,
            last_error: error,
        }
    }

    fn synthesize(&self, req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
        let res = self
            .tts
            .synthesize(&TtsSynthesisRequest {
                text: req.text.clone(),
                provider: self.provider_id.to_owned(),
                model: req.model_id.clone(),
                voice: req.voice.clone(),
                speed: req.speed,
                volume: req.volume,
            })
            .map_err(|err| {
                err.into_voice_error(
                    self.provider_id,
                    "tts",
                    Some(&req.model_id),
                    Some(&req.voice),
                )
            })?;
        Ok(SynthesisResult {
            provider_id: self.provider_id.to_owned(),
            wav_path: res.wav_path,
            format: AudioFormat {
                sample_rate_hz: 22_050,
                channels: 1,
                bits_per_sample: 16,
            },
            latency_ms: res.latency_ms,
            cache_hit: false,
        })
    }
}

struct VoiceRuntime {
    vad_by_speaker: HashMap<u16, EarshotVadSegmenter>,
    wake_word: WakeWordState,
    engine: TriggerEngine,
    orchestrator: VoiceSessionOrchestrator,
}

/// Central orchestrator for offline Voice Triggers (Earshot VAD + Wake Word KWS +
/// Command STT Vosk/Whisper + Trigger Engine + Local TTS + SQLite persistence).
type DiagnosticObserver = Arc<dyn Fn(&VoiceError, Option<&str>) + Send + Sync>;

#[derive(Clone)]
pub struct VoiceTriggerService {
    repo: VoiceTriggersRepository,
    diagnostic_observer: Arc<std::sync::RwLock<Option<DiagnosticObserver>>>,
    recognizer: Arc<dyn SpeechRecognizer>,
    whisper: Arc<WhisperRecognizer>,
    native_kws: Arc<NativeAcousticKwsDetector>,
    tts: Arc<dyn LocalTtsSynthesizer>,
    tts_output_dir: PathBuf,
    decoder: Arc<dyn VoiceAudioDecoder>,
    registry: VoiceProviderRegistry,
    model_manager: Arc<Mutex<ModelManager>>,
    runtime: Arc<Mutex<VoiceRuntime>>,
}

impl VoiceTriggerService {
    #[must_use]
    pub fn new(db: Database, data_root: &Path) -> Self {
        let mut svc = Self::with_whisper_and_adapters(
            db,
            Arc::new(VoskRecognizer::from_env(data_root)),
            Arc::new(WhisperRecognizer::from_env(data_root)),
            Arc::new(LocalTtsService::from_env(data_root)),
            Arc::new(StreamforgeVoiceAudioDecoder::new()),
        );
        svc.tts_output_dir = data_root.join("tts-cache");
        let native_kws = Arc::new(NativeAcousticKwsDetector::from_env(data_root));
        svc.registry.register_kws(native_kws.clone());
        svc.native_kws = native_kws;
        svc.sync_commercial_tts_providers();
        svc
    }

    #[must_use]
    pub fn with_adapters(
        db: Database,
        recognizer: Arc<dyn SpeechRecognizer>,
        tts: Arc<dyn LocalTtsSynthesizer>,
        decoder: Arc<dyn VoiceAudioDecoder>,
    ) -> Self {
        Self::with_whisper_and_adapters(
            db,
            recognizer,
            Arc::new(WhisperRecognizer::new(std::path::PathBuf::new())),
            tts,
            decoder,
        )
    }

    #[must_use]
    pub fn with_whisper_and_adapters(
        db: Database,
        recognizer: Arc<dyn SpeechRecognizer>,
        whisper: Arc<WhisperRecognizer>,
        tts: Arc<dyn LocalTtsSynthesizer>,
        decoder: Arc<dyn VoiceAudioDecoder>,
    ) -> Self {
        let registry = VoiceProviderRegistry::new();
        registry.register_metadata(
            ProviderCategory::Vad,
            "earshot",
            "Earshot 2.x Neural VAD",
            ProviderCapabilities {
                offline: true,
                streaming: true,
                supports_custom_models: false,
                commercial_opt_in: false,
                languages: vec!["multilingual".to_owned()],
                sample_rates_hz: vec![16_000],
            },
        );
        registry.set_state(
            ProviderCategory::Vad,
            "earshot",
            ProviderLifecycleState::Operational,
            Some("Pure-Rust 8-bit quantized RNN VAD".to_owned()),
            None,
        );
        registry.register_metadata(
            ProviderCategory::Vad,
            "energy_vad",
            "Adaptive Energy/RMS VAD (Ultra-Low CPU)",
            ProviderCapabilities {
                offline: true,
                streaming: true,
                supports_custom_models: false,
                commercial_opt_in: false,
                languages: vec!["multilingual".to_owned()],
                sample_rates_hz: vec![16_000],
            },
        );
        registry.set_state(
            ProviderCategory::Vad,
            "energy_vad",
            ProviderLifecycleState::Operational,
            Some("Pure-Rust RMS energy VAD fallback".to_owned()),
            None,
        );
        let native_kws = Arc::new(NativeAcousticKwsDetector::with_templates(Vec::new()));
        registry.register_kws(native_kws.clone());
        registry.register_kws(Arc::new(VoskWakeWordDetector::new(recognizer.clone())));
        registry.register_stt(Arc::new(WhisperSttProvider::new(
            whisper.clone(),
            DEFAULT_WHISPER_MODEL,
        )));
        registry.register_stt(Arc::new(VoskSttProvider::new(recognizer.clone())));
        registry.register_tts(Arc::new(LocalTtsProviderAdapter {
            provider_id: "piper",
            display_name: "Piper Neural TTS (Offline)",
            supports_custom_models: true,
            tts: tts.clone(),
        }));
        registry.register_tts(Arc::new(LocalTtsProviderAdapter {
            provider_id: "espeak-ng",
            display_name: "eSpeak NG (Offline Fallback)",
            supports_custom_models: false,
            tts: tts.clone(),
        }));

        let svc = Self {
            repo: VoiceTriggersRepository::new(db),
            diagnostic_observer: Arc::default(),
            recognizer,
            whisper,
            native_kws,
            tts,
            tts_output_dir: std::env::temp_dir().join("soundbot-remote-tts"),
            decoder,
            registry,
            model_manager: Arc::new(Mutex::new(ModelManager::new())),
            runtime: Arc::new(Mutex::new(VoiceRuntime {
                vad_by_speaker: HashMap::new(),
                wake_word: WakeWordState::new(),
                engine: TriggerEngine::new(),
                orchestrator: VoiceSessionOrchestrator::default(),
            })),
        };
        svc.sync_commercial_tts_providers();
        svc
    }

    /// Loads persisted opt-in commercial/remote TTS provider configurations from SQLite
    /// and registers their `TtsProvider` adapters in `VoiceProviderRegistry`.
    pub fn sync_commercial_tts_providers(&self) {
        for kind in [
            CommercialTtsKind::ElevenLabs,
            CommercialTtsKind::AzureSpeech,
            CommercialTtsKind::AmazonPolly,
            CommercialTtsKind::CustomRemote,
        ] {
            let adapter = match self.repo.get_provider_config("tts", kind.id()) {
                Ok(Some(stored)) => CommercialTtsAdapter::new(
                    kind,
                    CommercialTtsConfig {
                        enabled: stored.enabled,
                        endpoint_url: stored.data.endpoint_url,
                        api_key: stored.data.api_key,
                        region: stored.data.region,
                        voice_id: stored.data.voice_id,
                        timeout_ms: stored.data.timeout_ms,
                    },
                )
                .with_output_dir(self.tts_output_dir.clone()),
                _ => CommercialTtsAdapter::disabled(kind)
                    .with_output_dir(self.tts_output_dir.clone()),
            };
            self.registry.register_tts(Arc::new(adapter));
        }
    }

    /// Applies updated `VoiceSettings` immediately to live runtime components (session concurrency
    /// limits, command listening window, etc.).
    pub fn apply_settings_live(&self, settings: &VoiceSettings) {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.orchestrator
            .set_command_window(Duration::from_secs(u64::from(
                settings.wake_word_timeout_seconds.max(1),
            )));
    }

    /// Synchronizes the pure-domain `ModelManager` with live disk models and active SQLite settings.
    pub fn sync_model_manager(&self, data_root: &Path) -> AppResult<ModelStorageSummary> {
        let settings = self.repo.get_settings()?;
        let live_models = list_voice_models_with_runtime(data_root, &settings, &self.whisper);
        let mut mgr = self
            .model_manager
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *mgr = ModelManager::new();
        for item in live_models {
            let category = match item.kind.as_str() {
                "tts" => ProviderCategory::Tts,
                "kws" => ProviderCategory::Kws,
                "vad" => ProviderCategory::Vad,
                _ => ProviderCategory::Stt,
            };
            let disk_bytes = if item.installed {
                match item.provider.as_str() {
                    "whisper" => std::fs::metadata(whisper_models_dir(data_root).join(&item.id))
                        .map_or(0, |m| m.len()),
                    "piper" => std::fs::metadata(
                        piper_models_dir(data_root).join(format!("{}.onnx", item.id)),
                    )
                    .map_or(0, |m| m.len()),
                    "vosk" => dir_size_bytes(&models_root_dir(data_root).join(&item.id)),
                    "native_kws" | "rustpotter" | "kws_onnx" => {
                        std::fs::metadata(models_root_dir(data_root).join("kws").join(&item.id))
                            .map_or(0, |m| m.len())
                    }
                    _ => 0,
                }
            } else {
                0
            };
            let status = if item.active {
                ModelLifecycleStatus::Active
            } else if item.installed {
                ModelLifecycleStatus::Installed
            } else {
                ModelLifecycleStatus::NotInstalled
            };
            let manifest = ModelManifest {
                schema_version: 1,
                id: item.id,
                name: item.name,
                description: item.description,
                category,
                provider: item.provider,
                architecture: "offline".to_owned(),
                version: "1.0".to_owned(),
                format: "local".to_owned(),
                languages: vec![item.language],
                sample_rate_hz: Some(if category == ProviderCategory::Tts {
                    22_050
                } else {
                    16_000
                }),
                quantization: None,
                required_files: Vec::new(),
                optional_files: Vec::new(),
                sha256: None,
                disk_bytes,
                estimated_ram_mb: None,
                license: "open".to_owned(),
                commercial_restrictions: None,
                supported_arches: vec!["aarch64".to_owned(), "x86_64".to_owned()],
            };
            mgr.register_manifest(manifest, status, None);
        }
        Ok(mgr.storage_summary())
    }

    /// Safely switches the active model for `category` through `ModelManager` with real runtime
    /// validation, live provider preloading, unused-model unloading, and automatic rollback on failure.
    pub fn switch_active_model(
        &self,
        data_root: &Path,
        category: ProviderCategory,
        model_id: &str,
    ) -> AppResult<ManagedModelRecord> {
        let _ = self.sync_model_manager(data_root)?;
        let mut settings = self.repo.get_settings()?;

        let mut mgr = self
            .model_manager
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let record = mgr
            .switch_active_model(category, model_id, |manifest| {
                match category {
                    ProviderCategory::Stt => {
                        if let Some(stt) = self.registry.get_stt(&manifest.provider) {
                            stt.preload_model(&manifest.id)
                                .map_err(|err| err.to_string())?;
                        }
                    }
                    ProviderCategory::Tts if manifest.provider == "piper" => {
                        let onnx =
                            piper_models_dir(data_root).join(format!("{}.onnx", manifest.id));
                        let cfg =
                            piper_models_dir(data_root).join(format!("{}.onnx.json", manifest.id));
                        if !onnx.is_file() || !cfg.is_file() {
                            return Err(format!(
                                "Modelo Piper '{}' incompleto (esperado .onnx e .onnx.json)",
                                manifest.id
                            ));
                        }
                    }
                    _ => {}
                }
                Ok(())
            })
            .map_err(|error| {
                self.report_voice_error(&error, None);
                AppError::from(error)
            })?;
        drop(mgr);

        match category {
            ProviderCategory::Stt => {
                // Reclaim RAM from any other STT providers that previously held a resident model.
                for provider in self.registry.all_stt() {
                    if provider.id() != record.manifest.provider {
                        provider.unload_model();
                    }
                }
                settings.stt_provider.clone_from(&record.manifest.provider);
                settings.stt_model.clone_from(&record.manifest.id);
            }
            ProviderCategory::Tts => {
                settings.tts_provider.clone_from(&record.manifest.provider);
                settings.tts_model.clone_from(&record.manifest.id);
                settings.tts_voice.clone_from(&record.manifest.id);
            }
            ProviderCategory::Kws => {
                settings.wake_word_model.clone_from(&record.manifest.id);
                let _ = self.reload_kws_templates();
            }
            ProviderCategory::Vad => {
                settings.vad_provider.clone_from(&record.manifest.provider);
            }
        }
        self.repo.save_settings(&settings)?;
        Ok(record)
    }

    /// Synchronizes live runtime memory when a model is uninstalled or replaced on disk.
    pub fn on_model_uninstalled(&self, category: ProviderCategory, model_id: &str) {
        match category {
            ProviderCategory::Stt => {
                for provider in self.registry.all_stt() {
                    if provider.is_model_loaded(model_id) {
                        provider.unload_model();
                    }
                }
            }
            ProviderCategory::Kws => {
                let _ = self.reload_kws_templates();
            }
            ProviderCategory::Tts | ProviderCategory::Vad => {}
        }
    }

    /// Reloads custom `.wav` wake-word templates from `data/models/kws/` across registered KWS providers.
    pub fn reload_kws_templates(&self) -> usize {
        let mut total = 0;
        for detector in self.registry.all_kws() {
            let count = detector.reload_templates();
            total += count;
            let health = detector.health();
            self.registry.set_state(
                ProviderCategory::Kws,
                detector.id(),
                health.state,
                health.detail,
                health.last_error,
            );
        }
        total
    }

    #[must_use]
    pub const fn provider_registry(&self) -> &VoiceProviderRegistry {
        &self.registry
    }

    /// Probes all registered voice providers and returns their honest lifecycle health snapshots.
    #[must_use]
    pub fn refresh_provider_health(&self) -> Vec<ProviderHealth> {
        let settings = self.repo.get_settings().unwrap_or_default();
        let whisper_probe = self.whisper.probe(&settings.stt_model);
        self.registry.set_state(
            ProviderCategory::Stt,
            "whisper",
            if whisper_probe.available {
                ProviderLifecycleState::Operational
            } else {
                ProviderLifecycleState::Unavailable
            },
            Some(format!("model={}", settings.stt_model)),
            whisper_probe.error,
        );

        let vosk_probe = self.recognizer.probe();
        self.registry.set_state(
            ProviderCategory::Stt,
            "vosk",
            if vosk_probe.available {
                ProviderLifecycleState::Operational
            } else {
                ProviderLifecycleState::Unavailable
            },
            None,
            vosk_probe.error.clone(),
        );
        self.registry.set_state(
            ProviderCategory::Kws,
            "vosk_kws",
            if vosk_probe.available {
                ProviderLifecycleState::Operational
            } else {
                ProviderLifecycleState::Unavailable
            },
            Some("Restricted grammar [wake_word, [unk]]".to_owned()),
            vosk_probe.error,
        );

        for tts_probe in self.tts.probe_providers() {
            self.registry.set_state(
                ProviderCategory::Tts,
                &tts_probe.id,
                if tts_probe.available {
                    ProviderLifecycleState::Operational
                } else {
                    ProviderLifecycleState::Unavailable
                },
                None,
                tts_probe.error,
            );
        }

        self.registry.health_snapshot()
    }

    /// Returns active Voice Session Orchestrator snapshots (sweeping expired sessions first).
    #[must_use]
    pub fn active_sessions(&self) -> Vec<VoiceSessionSnapshot> {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.orchestrator.sweep_expired(std::time::Instant::now());
        rt.orchestrator.active_snapshots()
    }

    #[must_use]
    pub fn whisper(&self) -> &WhisperRecognizer {
        &self.whisper
    }

    #[must_use]
    pub fn repo(&self) -> &VoiceTriggersRepository {
        &self.repo
    }

    pub fn synthesize_tts(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        self.tts.synthesize(req)
    }

    /// Runs standalone offline STT on canonical 16 kHz mono PCM without executing any trigger
    /// or requiring an active `TeamSpeak` connection.
    pub fn transcribe_pcm_standalone(
        &self,
        pcm_16k_mono: &[i16],
        provider: &str,
        model: &str,
        language: &str,
        threads: u8,
    ) -> AppResult<crate::domain::voice::ports::RecognitionHypothesis> {
        let provider_id = provider.trim().to_ascii_lowercase();
        let stt = self.registry.get_stt(&provider_id).ok_or_else(|| {
            AppError::from(
                VoiceError::recoverable(&provider_id, "Provider STT não registrado").context(
                    "stt",
                    Some(model),
                    None,
                ),
            )
        })?;
        let result = stt
            .transcribe(&TranscriptionRequest {
                model_id: model.to_owned(),
                language: language.to_owned(),
                threads: threads.clamp(1, 8),
                timeout_ms: DEFAULT_WHISPER_TIMEOUT_MS,
                initial_prompt: Some(
                    "tocar música, pausar, retomar, pular, parar, volume, vídeo".into(),
                ),
                audio: AudioFrame::canonical_16k(
                    AudioSource::HttpUpload {
                        request_id: uuid::Uuid::new_v4().to_string(),
                    },
                    std::time::Instant::now(),
                    pcm_16k_mono.to_vec(),
                ),
            })
            .map_err(|error| {
                let error = error.context("stt", Some(model), None);
                self.report_voice_error(&error, None);
                AppError::from(error)
            })?;
        Ok(crate::domain::voice::ports::RecognitionHypothesis {
            text: result.text,
            confidence: result.confidence.unwrap_or(0.0),
            latency_ms: result.latency_ms,
        })
    }

    /// Synthesizes `text` using the configured local offline TTS provider, automatically
    /// falling back to local providers only when explicitly enabled in settings.
    pub fn synthesize_tts_with_fallback(
        &self,
        text: &str,
        settings: &VoiceSettings,
    ) -> AppResult<TtsSynthesisResult> {
        let (res, _provider) = self.synthesize_tts_with_fallback_and_provider(text, settings)?;
        Ok(res)
    }

    /// Synthesizes `text` using the selected TTS provider from `VoiceProviderRegistry` (local or
    /// enabled commercial/remote) and returns `(result, effective_provider_id)`.
    /// When `settings.tts_fallback_enabled` is true, commercial failures fall back to `piper` then
    /// `espeak-ng`, and `piper` failures fall back to `espeak-ng`.
    pub fn synthesize_tts_with_fallback_and_provider(
        &self,
        text: &str,
        settings: &VoiceSettings,
    ) -> AppResult<(TtsSynthesisResult, String)> {
        let (result, provider, _) = self.synthesize_tts_report(text, settings)?;
        Ok((result, provider))
    }

    pub fn set_diagnostic_observer(
        &self,
        observer: impl Fn(&VoiceError, Option<&str>) + Send + Sync + 'static,
    ) {
        *self
            .diagnostic_observer
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(observer));
    }

    fn report_voice_error(&self, error: &VoiceError, fallback: Option<&str>) {
        tracing::warn!(target: "soundbot::voice::diagnostic", correlation_id = %error.correlation_id,
            provider = %error.provider, code = %error.code, fallback_provider = ?fallback,
            details = %error.technical_details, "voice provider failure");
        let observer = self
            .diagnostic_observer
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(observer) = observer {
            observer(error, fallback);
        }
    }

    pub fn synthesize_tts_report(
        &self,
        text: &str,
        settings: &VoiceSettings,
    ) -> AppResult<(TtsSynthesisResult, String, Option<VoiceError>)> {
        let result = self.synthesize_tts_attempt(text, settings);
        match &result {
            Ok((_, provider, Some(error))) => self.report_voice_error(error, Some(provider)),
            Err(AppError::Voice(error)) => self.report_voice_error(error, None),
            _ => {}
        }
        result
    }

    fn synthesize_tts_attempt(
        &self,
        text: &str,
        settings: &VoiceSettings,
    ) -> AppResult<(TtsSynthesisResult, String, Option<VoiceError>)> {
        let primary_provider_id = settings.tts_provider.trim().to_ascii_lowercase();
        let primary_req = SynthesisRequest {
            text: text.to_owned(),
            provider_id: primary_provider_id.clone(),
            model_id: settings.tts_model.clone(),
            voice: settings.tts_voice.clone(),
            language: settings.language.clone(),
            speed: settings.tts_speed,
            volume: settings.tts_volume,
            speaker_id: None,
        };
        let primary_result = match self.registry.get_tts(&primary_provider_id) {
            Some(provider) => provider
                .synthesize(&primary_req)
                .map(|res| TtsSynthesisResult {
                    wav_path: res.wav_path,
                    latency_ms: res.latency_ms,
                })
                .map_err(|error| {
                    AppError::from(error.context(
                        "tts",
                        Some(&settings.tts_model),
                        Some(&settings.tts_voice),
                    ))
                }),
            None => Err(VoiceError::recoverable(
                &primary_provider_id,
                format!(
                    "Provider TTS '{primary_provider_id}' não registrado no VoiceProviderRegistry"
                ),
            )
            .context("tts", Some(&settings.tts_model), Some(&settings.tts_voice))
            .into()),
        };

        let primary_result = primary_result.map_err(|error| match error {
            AppError::Voice(_) => error,
            other => VoiceError::recoverable(&primary_provider_id, other.to_string())
                .context("tts", Some(&settings.tts_model), Some(&settings.tts_voice))
                .into(),
        });
        match primary_result {
            Ok(res) => Ok((res, primary_provider_id, None)),
            Err(primary_err) if settings.tts_fallback_enabled => {
                let fallbacks: &[&str] =
                    if primary_provider_id == "espeak-ng" || primary_provider_id == "espeak" {
                        &[]
                    } else if primary_provider_id == "piper" {
                        &["espeak-ng"]
                    } else {
                        &["piper", "espeak-ng"]
                    };

                for &fb_id in fallbacks {
                    tracing::warn!(
                        target: "soundbot::voice::tts",
                        primary_provider = %primary_provider_id,
                        fallback_provider = fb_id,
                        error = %primary_err,
                        "primary TTS provider failed; attempting local fallback"
                    );
                    if let Some(fb_provider) = self.registry.get_tts(fb_id) {
                        let (fb_model, fb_voice) = if fb_id == "piper" {
                            (
                                "pt_BR-faber-medium".to_owned(),
                                "pt_BR-faber-medium".to_owned(),
                            )
                        } else {
                            ("espeak-ng".to_owned(), "pt-br".to_owned())
                        };
                        if let Ok(res) = fb_provider
                            .synthesize(&SynthesisRequest {
                                text: text.to_owned(),
                                provider_id: fb_id.to_owned(),
                                model_id: fb_model,
                                voice: fb_voice,
                                language: settings.language.clone(),
                                speed: settings.tts_speed,
                                volume: settings.tts_volume,
                                speaker_id: None,
                            })
                            .inspect_err(|error| self.report_voice_error(error, None))
                        {
                            return Ok((
                                TtsSynthesisResult {
                                    wav_path: res.wav_path,
                                    latency_ms: res.latency_ms,
                                },
                                fb_id.to_owned(),
                                match primary_err {
                                    AppError::Voice(error) => Some(*error),
                                    _ => None,
                                },
                            ));
                        }
                    }
                }
                Err(primary_err)
            }
            Err(err) => Err(err),
        }
    }

    /// Transitions the speaker's `VoiceSessionOrchestrator` session from `Acknowledging`
    /// into `ListeningCommand` right after `"Como posso ajudar?"` finishes playing, opening
    /// the command capture window at `Instant::now()` so older buffered audio is rejected as stale.
    pub fn on_acknowledgement_finished(
        &self,
        client_id: u16,
        speaker_uid: Option<&str>,
        timeout_seconds: u32,
    ) {
        let now = std::time::Instant::now();
        let source = AudioSource::TeamSpeak {
            client_id,
            user_uid: speaker_uid.map(str::to_owned),
            channel_id: None,
        };
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.orchestrator
            .set_command_window(Duration::from_secs(u64::from(timeout_seconds.max(1))));
        if rt
            .orchestrator
            .on_acknowledgement_finished(&source, now)
            .is_err()
        {
            // Legacy fallback if called without an Acknowledging session.
            let _ = rt.orchestrator.on_wake_detected(
                source,
                uuid::Uuid::new_v4(),
                "whisper".to_owned(),
                ActivationPolicy::SinglePhrase,
                false,
                now,
            );
        }
        rt.wake_word.activate(
            client_id,
            Duration::from_secs(u64::from(timeout_seconds.max(1))),
        );
    }

    /// Extends the active wake-word command window for `client_id` (e.g., right after
    /// finishing the spoken `"Como posso ajudar?"` prompt).
    pub fn renew_wake_word_window(&self, client_id: u16, timeout_seconds: u32) {
        self.on_acknowledgement_finished(client_id, None, timeout_seconds);
    }

    /// Resets per-speaker VAD buffers (called after the bot finishes speaking TTS so no
    /// residual microphone echo frames carry over into the next command).
    pub fn clear_vad_buffers(&self) {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for vad in rt.vad_by_speaker.values_mut() {
            vad.reset();
        }
    }

    pub fn providers(&self) -> Vec<VoiceProvider> {
        let whisper_model = self.repo.get_settings().map_or_else(
            |_| crate::domain::voice::whisper::DEFAULT_WHISPER_MODEL.to_owned(),
            |s| {
                if s.stt_provider == "whisper" {
                    s.stt_model
                } else {
                    crate::domain::voice::whisper::DEFAULT_WHISPER_MODEL.to_owned()
                }
            },
        );
        let mut list = vec![self.recognizer.probe(), self.whisper.probe(&whisper_model)];
        list.extend(self.tts.probe_providers());
        list
    }

    /// Reports the honest operational status of Voice Triggers.
    /// Never claims `listening` when disabled, when active STT model is missing, or when
    /// live `TeamSpeak` audio decoding is unavailable.
    pub fn status(&self, ts_connected: bool) -> AppResult<VoiceRecognitionStatus> {
        let settings = self.repo.get_settings()?;
        let last_recognized_at = self.repo.last_recognized_at()?;

        if !settings.enabled {
            return Ok(VoiceRecognitionStatus {
                state: "disabled".to_owned(),
                detail: "Reconhecimento de voz desativado por padrão nas configurações.".to_owned(),
                last_recognized_at,
            });
        }

        let kws_id = if settings.wake_word_provider.eq_ignore_ascii_case("vosk")
            || settings.wake_word_provider.trim().is_empty()
        {
            "vosk_kws"
        } else {
            settings.wake_word_provider.as_str()
        };
        let kws_health = self.registry.get_kws(kws_id).map(|d| d.health());
        if let Some(health) = kws_health {
            if !matches!(
                health.state,
                ProviderLifecycleState::Operational | ProviderLifecycleState::Configured
            ) {
                return Ok(VoiceRecognitionStatus {
                    state: "unavailable".to_owned(),
                    detail: health.last_error.unwrap_or_else(|| {
                        format!(
                            "Provider KWS '{}' indisponível no ambiente atual.",
                            health.display_name
                        )
                    }),
                    last_recognized_at,
                });
            }
        } else {
            return Ok(VoiceRecognitionStatus {
                state: "unavailable".to_owned(),
                detail: format!("Provider KWS '{kws_id}' não registrado."),
                last_recognized_at,
            });
        }

        let stt_health = self
            .registry
            .get_stt(&settings.stt_provider)
            .map(|s| s.health());
        if let Some(health) = stt_health {
            if !matches!(
                health.state,
                ProviderLifecycleState::Operational | ProviderLifecycleState::Configured
            ) {
                return Ok(VoiceRecognitionStatus {
                    state: "unavailable".to_owned(),
                    detail: health.last_error.unwrap_or_else(|| {
                        format!(
                            "Provider STT '{}' indisponível no ambiente atual.",
                            health.display_name
                        )
                    }),
                    last_recognized_at,
                });
            }
        } else {
            return Ok(VoiceRecognitionStatus {
                state: "unavailable".to_owned(),
                detail: format!("Provider STT '{}' não registrado.", settings.stt_provider),
                last_recognized_at,
            });
        }

        if !self.decoder.is_available() {
            return Ok(VoiceRecognitionStatus {
                state: "degraded".to_owned(),
                detail: self.decoder.unavailable_reason().unwrap_or_else(|| {
                    "STT pronto; captura de áudio ao vivo do TeamSpeak aguardando adapter Opus->PCM."
                        .to_owned()
                }),
                last_recognized_at,
            });
        }

        if !ts_connected {
            return Ok(VoiceRecognitionStatus {
                state: "degraded".to_owned(),
                detail: "STT offline pronto, mas o bot está desconectado do TeamSpeak.".to_owned(),
                last_recognized_at,
            });
        }

        let mode_label = match settings.recognition_mode {
            VoiceRecognitionMode::Restricted => "gramática restrita",
            VoiceRecognitionMode::Free => "reconhecimento livre",
        };
        let detail = format!(
            "KWS '{kws_id}' + STT '{}' ({}, idioma {}, {mode_label}).",
            settings.stt_provider, settings.stt_model, settings.language
        );

        Ok(VoiceRecognitionStatus {
            state: "listening".to_owned(),
            detail,
            last_recognized_at,
        })
    }

    /// Runs the text simulator (`POST /api/voice-triggers/simulate`).
    /// When `dry_run` is true, never dispatches actions and logs metadata with `status = simulated`.
    pub fn simulate_text(
        &self,
        text: &str,
        dry_run: bool,
        speaker_roles: Vec<String>,
    ) -> AppResult<VoiceSimulationResult> {
        let started = Instant::now();
        let settings = self.repo.get_settings()?;
        let triggers = self.repo.list_triggers()?;
        let ctx = TriggerEvaluationContext {
            raw_text: text.to_owned(),
            confidence: 0.95,
            wake_word_active: false,
            speaker_roles,
            dry_run,
        };

        let eval = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.engine.evaluate(&settings, &triggers, &ctx)
        };
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);

        match eval {
            Ok(matched) => {
                self.repo.record_history(&NewVoiceHistoryEntry {
                    trigger_id: Some(matched.trigger.id.clone()),
                    trigger_name: matched.trigger.name.clone(),
                    phrase_matched: matched.phrase_matched.clone(),
                    spoken_text: Some(matched.spoken_text.clone()),
                    action: Some(matched.trigger.action.clone()),
                    status: if dry_run {
                        VoiceHistoryStatus::Simulated
                    } else {
                        VoiceHistoryStatus::Completed
                    },
                    confidence: matched.confidence,
                    latency_ms,
                    error: None,
                })?;

                Ok(VoiceSimulationResult {
                    recognized: true,
                    matched_trigger: Some(MatchedTriggerSummary {
                        id: matched.trigger.id,
                        name: matched.trigger.name,
                        action: matched.trigger.action,
                    }),
                    phrase_matched: Some(matched.phrase_matched),
                    parameters: matched.parameters,
                    confidence: matched.confidence,
                    response_tts: matched.response_tts,
                    message: if dry_run {
                        "Comando reconhecido. Nenhuma ação foi executada.".to_owned()
                    } else {
                        "Comando reconhecido.".to_owned()
                    },
                })
            }
            Err(rejection) => {
                // Never persist empty/noise utterances (`fala_vazia`) into SQLite history.
                if rejection != TriggerRejection::EmptyUtterance {
                    // Privacy guarantee: store only short ignore reason, NEVER the raw text.
                    self.repo.record_history(&NewVoiceHistoryEntry {
                        trigger_id: None,
                        trigger_name: "Sem correspondência".to_owned(),
                        phrase_matched: rejection.short_reason().to_owned(),
                        spoken_text: None,
                        action: None,
                        status: VoiceHistoryStatus::Ignored,
                        confidence: 0.0,
                        latency_ms,
                        error: None,
                    })?;
                }

                Ok(VoiceSimulationResult {
                    recognized: false,
                    matched_trigger: None,
                    phrase_matched: None,
                    parameters: VoiceActionParameters::default(),
                    confidence: 0.0,
                    response_tts: None,
                    message: rejection.human_message(),
                })
            }
        }
    }

    /// Processes a decoded 16 kHz mono s16le PCM frame through the full offline pipeline:
    /// WebRTC VAD -> Wake Word (restricted Vosk) -> STT (restricted default / free optional)
    /// -> Trigger Engine -> History metadata recording (never storing raw transcripts).
    pub fn process_pcm_frame(&self, frame: &VoicePcmFrame) -> AppResult<Vec<LiveVoiceOutcome>> {
        let settings = self.repo.get_settings()?;
        if !settings.enabled {
            return Ok(vec![LiveVoiceOutcome::Rejected(TriggerRejection::Disabled)]);
        }

        let utterances = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let vad = rt.vad_by_speaker.entry(frame.speaker_id).or_default();
            vad.push_pcm(&frame.samples)
        };

        if utterances.is_empty() {
            return Ok(vec![LiveVoiceOutcome::Buffering]);
        }

        let triggers = self.repo.list_triggers()?;
        let mut outcomes = Vec::with_capacity(utterances.len());

        for pcm in utterances {
            outcomes.extend(self.process_utterance_at(
                &settings,
                &triggers,
                frame,
                &pcm,
                std::time::Instant::now(),
            )?);
        }
        Ok(outcomes)
    }

    /// Segments incoming 16 kHz mono PCM samples for `speaker_id` using Earshot 2.x neural VAD
    /// without touching SQLite or running STT. Safe to invoke on the fast audio ingress loop.
    pub fn segment_pcm_samples(&self, speaker_id: u16, samples: &[i16]) -> Vec<Vec<i16>> {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vad = rt.vad_by_speaker.entry(speaker_id).or_default();
        vad.push_pcm(samples)
    }

    /// Flushes any buffered speech segment for `speaker_id` from VAD without running STT.
    pub fn flush_vad_utterance(&self, speaker_id: u16) -> Option<Vec<i16>> {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.vad_by_speaker
            .get_mut(&speaker_id)
            .and_then(EarshotVadSegmenter::flush)
    }

    /// Evaluates a completed VAD-segmented 16 kHz mono PCM utterance through Wake Word,
    /// `VoiceSessionOrchestrator`, `VoiceProviderRegistry` STT, and `TriggerEngine`.
    pub fn evaluate_segmented_utterance(
        &self,
        client_id: u16,
        speaker_uid: Option<String>,
        speaker_name: Option<String>,
        speaker_roles: Vec<String>,
        pcm: &[i16],
    ) -> AppResult<Vec<LiveVoiceOutcome>> {
        self.evaluate_segmented_utterance_at(
            client_id,
            speaker_uid,
            speaker_name,
            speaker_roles,
            pcm,
            std::time::Instant::now(),
        )
    }

    /// Evaluates a completed VAD-segmented utterance with an explicit capture timestamp
    /// (`captured_at`) so [`VoiceSessionOrchestrator`] can reject stale audio captured before
    /// the listening window opened.
    pub fn evaluate_segmented_utterance_at(
        &self,
        client_id: u16,
        speaker_uid: Option<String>,
        speaker_name: Option<String>,
        speaker_roles: Vec<String>,
        pcm: &[i16],
        captured_at: std::time::Instant,
    ) -> AppResult<Vec<LiveVoiceOutcome>> {
        let settings = self.repo.get_settings()?;
        if !settings.enabled {
            return Ok(Vec::new());
        }
        let triggers = self.repo.list_triggers()?;
        let frame = VoicePcmFrame {
            speaker_id: client_id,
            speaker_uid,
            speaker_name,
            speaker_roles,
            sample_rate: VOICE_SAMPLE_RATE_HZ,
            samples: Vec::new(),
        };
        self.process_utterance_at(&settings, &triggers, &frame, pcm, captured_at)
    }

    /// Flushes any buffered speech segment for `client_id` when `TeamSpeak` signals
    /// end-of-speech (empty `PT_VOICE` payload) and evaluates it through Wake Word + Vosk.
    pub fn flush_speaker_utterance(
        &self,
        client_id: u16,
        speaker_uid: Option<String>,
        speaker_name: Option<String>,
        speaker_roles: Vec<String>,
    ) -> AppResult<Vec<LiveVoiceOutcome>> {
        let settings = self.repo.get_settings()?;
        if !settings.enabled {
            return Ok(Vec::new());
        }

        let utterance = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.vad_by_speaker
                .get_mut(&client_id)
                .and_then(EarshotVadSegmenter::flush)
        };

        let Some(pcm) = utterance else {
            return Ok(Vec::new());
        };

        let triggers = self.repo.list_triggers()?;
        let frame = VoicePcmFrame {
            speaker_id: client_id,
            speaker_uid,
            speaker_name,
            speaker_roles,
            sample_rate: VOICE_SAMPLE_RATE_HZ,
            samples: Vec::new(),
        };
        self.process_utterance_at(
            &settings,
            &triggers,
            &frame,
            &pcm,
            std::time::Instant::now(),
        )
    }

    #[allow(clippy::too_many_lines)]
    fn process_utterance_at(
        &self,
        settings: &VoiceSettings,
        triggers: &[crate::infrastructure::repositories::voice_triggers::VoiceTrigger],
        frame: &VoicePcmFrame,
        pcm: &[i16],
        captured_at: std::time::Instant,
    ) -> AppResult<Vec<LiveVoiceOutcome>> {
        let now = std::time::Instant::now();
        let dev_log = is_dev_voice_logging();
        let utterance_ms =
            (pcm.len() * 1000) / usize::try_from(VOICE_SAMPLE_RATE_HZ).unwrap_or(16_000);
        let source = AudioSource::TeamSpeak {
            client_id: frame.speaker_id,
            user_uid: frame.speaker_uid.clone(),
            channel_id: None,
        };
        let audio_frame = AudioFrame::canonical_16k(source.clone(), captured_at, pcm.to_vec());

        // Sync orchestrator command window and check session state for this speaker/origin.
        let session_state = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.orchestrator
                .set_command_window(Duration::from_secs(u64::from(
                    settings.wake_word_timeout_seconds.max(1),
                )));
            rt.orchestrator.sweep_expired(now);
            rt.orchestrator.state_for(&source)
        };

        if session_state == VoiceSessionState::Acknowledging {
            // Bot is currently speaking "Como posso ajudar?" — ignore audio until ack completes.
            return Ok(Vec::new());
        }

        let wake_already_active = session_state == VoiceSessionState::ListeningCommand;
        if dev_log {
            tracing::info!(
                speaker_id = frame.speaker_id,
                utterance_ms,
                ?session_state,
                stt_provider = %settings.stt_provider,
                stt_model = %settings.stt_model,
                timeout_s = settings.wake_word_timeout_seconds,
                "[DEV][VOICE] utterance recebida do VAD"
            );
        }

        // Step 1: If no active ListeningCommand session, run KWS through VoiceProviderRegistry.
        let policy = if settings.activation_policy == "single_phrase" {
            ActivationPolicy::SinglePhrase
        } else {
            ActivationPolicy::Isolated
        };
        let mut wake_confidence: Option<f64> = None;

        if wake_already_active {
            // Active ListeningCommand session: validate freshness (reject stale audio captured
            // before acknowledgement finished!) and transition ListeningCommand -> Transcribing.
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match rt.orchestrator.begin_transcribing(&audio_frame, now) {
                Ok(_) => {}
                Err(SessionTransitionError::StaleAudio) => {
                    tracing::debug!(
                        target: "soundbot::voice::session",
                        speaker_id = frame.speaker_id,
                        "discarding stale audio captured before listening window opened"
                    );
                    return Ok(Vec::new());
                }
                Err(SessionTransitionError::SessionExpired) => {
                    return Ok(vec![LiveVoiceOutcome::Rejected(
                        TriggerRejection::WakeWordMissing,
                    )]);
                }
                Err(_) => return Ok(Vec::new()),
            }
        } else {
            if settings.wake_word.trim().is_empty() {
                return Ok(vec![LiveVoiceOutcome::Rejected(
                    TriggerRejection::WakeWordMissing,
                )]);
            }
            let kws_id = if settings.wake_word_provider.eq_ignore_ascii_case("vosk")
                || settings.wake_word_provider.trim().is_empty()
            {
                "vosk_kws"
            } else {
                settings.wake_word_provider.as_str()
            };
            let detector = self.registry.get_kws(kws_id).ok_or_else(|| {
                AppError::service_unavailable(format!(
                    "Provider KWS '{kws_id}' não registrado no VoiceProviderRegistry"
                ))
            })?;
            let kws_res = detector
                .detect(
                    pcm,
                    &settings.wake_word,
                    settings.wake_word_sensitivity,
                    policy,
                )
                .map_err(|error| {
                    let error = error.context("kws", Some(&settings.wake_word_model), None);
                    self.report_voice_error(&error, None);
                    AppError::from(error)
                })?;
            if dev_log {
                let pcm_peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                tracing::info!(
                    speaker_id = frame.speaker_id,
                    kws_provider = kws_id,
                    ?policy,
                    detected = kws_res.detected,
                    score = ?kws_res.score,
                    threshold = crate::domain::voice::wake_word::kws_confidence_threshold(
                        settings.wake_word_sensitivity
                    ),
                    pcm_peak,
                    latency_ms = kws_res.latency_ms,
                    "[DEV][VOICE] resultado KWS"
                );
            }
            if !kws_res.detected {
                return Ok(vec![LiveVoiceOutcome::Rejected(
                    TriggerRejection::WakeWordMissing,
                )]);
            }
            let conf = kws_res.score.unwrap_or(0.0);
            wake_confidence = Some(conf);

            let isolated_only = policy == ActivationPolicy::Isolated;
            let wake_at = if isolated_only {
                now
            } else {
                captured_at.min(now)
            };
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let wake_transition = rt.orchestrator.on_wake_detected(
                source.clone(),
                uuid::Uuid::new_v4(),
                settings.stt_provider.clone(),
                if isolated_only {
                    ActivationPolicy::Isolated
                } else {
                    ActivationPolicy::SinglePhrase
                },
                isolated_only,
                wake_at,
            );
            if let Err(err) = wake_transition {
                tracing::debug!(
                    target: "soundbot::voice::session",
                    speaker_id = frame.speaker_id,
                    ?err,
                    "wake word activation rejected by session orchestrator"
                );
                let rejection = match err {
                    SessionTransitionError::InCooldown => TriggerRejection::CooldownActive {
                        trigger_name: "voice_session".to_owned(),
                    },
                    _ => TriggerRejection::WakeWordMissing,
                };
                return Ok(vec![LiveVoiceOutcome::Rejected(rejection)]);
            }
            if isolated_only {
                // Isolated wake word: enter Acknowledging, speak "Como posso ajudar?", do NOT run STT yet.
                return Ok(vec![LiveVoiceOutcome::WakeWordDetected {
                    confidence: conf,
                }]);
            }
            // Single-phrase with command text: immediately transition ListeningCommand -> Transcribing.
            if let Err(err) = rt.orchestrator.begin_transcribing(&audio_frame, now) {
                tracing::debug!(
                    target: "soundbot::voice::session",
                    speaker_id = frame.speaker_id,
                    ?err,
                    "single-phrase transition to Transcribing rejected"
                );
                return Ok(Vec::new());
            }
        }

        let has_enabled_pattern_trigger = triggers
            .iter()
            .any(|t| t.enabled && t.match_type == VoiceMatchType::Pattern);

        // Step 2: Dispatch command STT exclusively through VoiceProviderRegistry (pure DIP).
        let stt = self
            .registry
            .get_stt(&settings.stt_provider)
            .ok_or_else(|| {
                AppError::from(
                    VoiceError::recoverable(
                        &settings.stt_provider,
                        format!(
                            "Provider STT '{}' não registrado no VoiceProviderRegistry",
                            settings.stt_provider
                        ),
                    )
                    .context("stt", Some(&settings.stt_model), None),
                )
            })?;
        let stt_req = TranscriptionRequest {
            model_id: settings.stt_model.clone(),
            language: settings.language.clone(),
            threads: settings.whisper_threads,
            timeout_ms: DEFAULT_WHISPER_TIMEOUT_MS,
            // Hardened prompt: NEVER include the wake word so Whisper never hallucinates it.
            initial_prompt: Some(
                "tocar música, pausar, retomar, pular, parar, volume, vídeo".to_owned(),
            ),
            audio: audio_frame.clone(),
        };
        let hyp = if settings.recognition_mode == VoiceRecognitionMode::Restricted {
            let grammar = build_restricted_grammar(&settings.wake_word, triggers);
            let mut tr = stt
                .transcribe_restricted(&stt_req, &grammar)
                .map_err(|error| {
                    let error = error.context("stt", Some(&settings.stt_model), None);
                    self.report_voice_error(&error, None);
                    AppError::from(error)
                })?;
            if has_enabled_pattern_trigger
                && tr.text.contains("[unk]")
                && let Ok(free_res) = stt.transcribe(&stt_req)
                && !free_res.text.trim().is_empty()
            {
                tr = free_res;
            }
            crate::domain::voice::ports::RecognitionHypothesis {
                text: tr.text,
                confidence: tr.confidence.unwrap_or(0.95),
                latency_ms: tr.latency_ms,
            }
        } else {
            let tr = stt.transcribe(&stt_req).map_err(|error| {
                let error = error.context("stt", Some(&settings.stt_model), None);
                self.report_voice_error(&error, None);
                AppError::from(error)
            })?;
            crate::domain::voice::ports::RecognitionHypothesis {
                text: tr.text,
                confidence: tr.confidence.unwrap_or(0.95),
                latency_ms: tr.latency_ms,
            }
        };

        if dev_log {
            tracing::info!(
                speaker_id = frame.speaker_id,
                stt_provider = %settings.stt_provider,
                latency_ms = hyp.latency_ms,
                confidence = hyp.confidence,
                "[DEV][VOICE] transcrição STT concluída"
            );
        }

        let ctx = TriggerEvaluationContext {
            raw_text: hyp.text.clone(),
            confidence: hyp.confidence,
            wake_word_active: true,
            speaker_roles: frame.speaker_roles.clone(),
            dry_run: false,
        };

        let eval = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let res = rt.engine.evaluate(settings, triggers, &ctx);
            if res.is_ok() {
                if rt.orchestrator.begin_executing(&source).is_err() {
                    return Ok(Vec::new());
                }
                rt.orchestrator.finish_session(
                    &source,
                    SessionCloseReason::Completed,
                    std::time::Instant::now(),
                );
                rt.wake_word.consume(frame.speaker_id);
            }
            res
        };

        match eval {
            Ok(matched) => {
                let mut outcomes = Vec::with_capacity(2);
                if let Some(conf) = wake_confidence {
                    outcomes.push(LiveVoiceOutcome::WakeWordDetected { confidence: conf });
                }
                outcomes.push(LiveVoiceOutcome::Matched(Box::new(matched)));
                Ok(outcomes)
            }
            Err(TriggerRejection::EmptyUtterance) => {
                let mut rt = self
                    .runtime
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                rt.orchestrator.finish_session(
                    &source,
                    SessionCloseReason::NoCommandMatched,
                    std::time::Instant::now(),
                );
                Ok(vec![LiveVoiceOutcome::Rejected(
                    TriggerRejection::EmptyUtterance,
                )])
            }
            Err(rejection) => {
                let fallback_text = match &rejection {
                    TriggerRejection::PermissionDenied { .. } if settings.tts_enabled => {
                        Some("Você não possui permissão para executar esse comando.".to_owned())
                    }
                    TriggerRejection::NoMatch | TriggerRejection::LowConfidence { .. }
                        if !settings.unrecognized_response_tts.trim().is_empty() =>
                    {
                        Some(settings.unrecognized_response_tts.trim().to_owned())
                    }
                    _ => None,
                };

                {
                    let mut rt = self
                        .runtime
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    rt.orchestrator.finish_session(
                        &source,
                        SessionCloseReason::NoCommandMatched,
                        std::time::Instant::now(),
                    );
                    if fallback_text.is_some() {
                        rt.wake_word.consume(frame.speaker_id);
                    }
                }

                let intercepted = hyp.text.trim();
                let raw_spoken = (!intercepted.is_empty()).then(|| intercepted.to_owned());

                self.repo.record_history(&NewVoiceHistoryEntry {
                    trigger_id: None,
                    trigger_name: "Ignorado".to_owned(),
                    phrase_matched: rejection.short_reason().to_owned(),
                    spoken_text: raw_spoken,
                    action: None,
                    status: VoiceHistoryStatus::Ignored,
                    confidence: hyp.confidence,
                    latency_ms: hyp.latency_ms,
                    error: None,
                })?;

                let mut outcomes = vec![LiveVoiceOutcome::Rejected(rejection)];
                if let Some(text) = fallback_text {
                    outcomes.push(LiveVoiceOutcome::SpeakFallback { text });
                }
                Ok(outcomes)
            }
        }
    }
}

fn is_dev_voice_logging() -> bool {
    !matches!(
        std::env::var("NODE_ENV").as_deref(),
        Ok("production" | "test")
    )
}

fn command_dispatch_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

async fn speak_tts_and_clear_vad(
    state: &AppState,
    settings: &VoiceSettings,
    text: &str,
) -> AppResult<()> {
    let voice_for_tts = state.voice.clone();
    let settings_for_tts = settings.clone();
    let owned_text = text.to_owned();
    let (tts_res, _, _) = tokio::task::spawn_blocking(move || {
        voice_for_tts.synthesize_tts_report(&owned_text, &settings_for_tts)
    })
    .await
    .map_err(|err| {
        crate::shared::error::AppError::internal(format!("TTS synthesis task join error: {err}"))
    })??;

    let wav_path = tts_res.wav_path;
    let play_res = play_tts_wav_to_teamspeak(state, &wav_path, settings.tts_volume).await;
    let _ = std::fs::remove_file(&wav_path);
    state.voice.clear_vad_buffers();
    play_res
}

/// Strictly sequences pre-action TTS confirmation before executing the action.
///
/// Policy:
/// 1. When `confirmation` is `Some(text)`, `speak(text)` is awaited to full completion
///    **before** `execute()` is invoked (zero fixed sleeps or duration estimates).
/// 2. If `speak(text)` fails, logs a warning and still executes `execute()` once so
///    TTS outages never break bot availability or trigger duplicate executions.
/// 3. When `confirmation` is `None` (TTS disabled or empty template), runs `execute()` directly.
pub async fn run_confirmed_action<S, SFut, E, EFut, T>(
    confirmation: Option<&str>,
    speak: S,
    execute: E,
) -> AppResult<T>
where
    S: FnOnce(&str) -> SFut,
    SFut: Future<Output = AppResult<()>>,
    E: FnOnce() -> EFut,
    EFut: Future<Output = AppResult<T>>,
{
    if let Some(text) = confirmation.map(str::trim).filter(|t| !t.is_empty())
        && let Err(err) = speak(text).await
    {
        tracing::warn!(
            error = %err,
            "pre-action TTS confirmation failed; continuing with action execution fallback"
        );
    }
    execute().await
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            total = total.saturating_add(std::fs::metadata(&p).map_or(0, |m| m.len()));
        } else if p.is_dir() {
            total = total.saturating_add(dir_size_bytes(&p));
        }
    }
    total
}

mod listener;
