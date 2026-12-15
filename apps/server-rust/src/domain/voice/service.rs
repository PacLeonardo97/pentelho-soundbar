use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::actions::{ActionDispatcher, spoken_error_for_action};
use crate::domain::voice::configuration::{
    NewVoiceHistoryEntry, VoiceActionParameters, VoiceHistoryStatus, VoiceMatchType,
    VoiceRecognitionMode, VoiceRepository, VoiceSettings, clamp_wake_word_timeout,
};
use crate::domain::voice::engine::{
    ActivationPolicy, AudioFrame, AudioSource, ManagedModelRecord, ModelManager,
    ModelStorageSummary, ProviderCategory, ProviderHealth, ProviderLifecycleState,
    SessionCloseReason, SessionTransitionError, SynthesisRequest, SystemVoiceClock,
    TranscriptionRequest, VoiceClock, VoiceError, VoiceProviderRegistry, VoiceSessionOrchestrator,
    VoiceSessionSnapshot, VoiceSessionState,
};
use crate::domain::voice::ports::{
    DEFAULT_WHISPER_TIMEOUT_MS, ProviderConfigurator, VoiceModelCatalog, WhisperRuntime,
};
use crate::domain::voice::ports::{
    RawTeamspeakVoicePacket, TtsSynthesisRequest, TtsSynthesisResult, VOICE_SAMPLE_RATE_HZ,
    VoiceAudioDecoder, VoicePcmFrame, VoiceProvider,
};
use crate::domain::voice::streamforge_adapter::{is_bot_speaking, play_tts_wav_to_teamspeak};
use crate::domain::voice::trigger_engine::{
    TriggerEngine, TriggerEvaluationContext, TriggerMatch, TriggerRejection,
    build_restricted_grammar,
};
use crate::domain::voice::wake_word::WakeWordState;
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
    WakeWordDetected {
        confidence: f64,
        session_id: uuid::Uuid,
    },
    Matched(Box<TriggerMatch>),
    SpeakFallback {
        text: String,
    },
    Rejected(TriggerRejection),
}

/// Transport-agnostic notification emitted when a `ListeningCommand` session expires on timeout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredVoiceSession {
    pub session: VoiceSessionSnapshot,
    pub fallback_text: Option<String>,
}

struct VoiceVadSlot {
    provider: Box<dyn crate::domain::voice::engine::VadProvider>,
    last_seen: Instant,
}

struct VoiceRuntime {
    vad_by_speaker: HashMap<u16, VoiceVadSlot>,
    vad_provider: String,
    wake_word: WakeWordState,
    engine: TriggerEngine,
    orchestrator: VoiceSessionOrchestrator,
}

/// Central orchestrator for offline Voice Triggers (Earshot VAD + Wake Word KWS +
/// Command STT Vosk/Whisper + Trigger Engine + Local TTS + SQLite persistence).
type DiagnosticObserver = Arc<dyn Fn(&VoiceError, Option<&str>) + Send + Sync>;

#[derive(Clone)]
pub struct VoiceTriggerService {
    repo: Arc<dyn VoiceRepository>,
    diagnostic_observer: Arc<std::sync::RwLock<Option<DiagnosticObserver>>>,
    whisper: Arc<dyn WhisperRuntime>,
    tts_output_dir: PathBuf,
    decoder: Arc<dyn VoiceAudioDecoder>,
    registry: VoiceProviderRegistry,
    model_manager: Arc<Mutex<ModelManager>>,
    runtime: Arc<Mutex<VoiceRuntime>>,
    configurator: Arc<dyn ProviderConfigurator>,
    catalog: Arc<dyn VoiceModelCatalog>,
    model_switch: Arc<Mutex<()>>,
    clock: Arc<dyn VoiceClock>,
}

pub(crate) struct VoiceServiceDependencies {
    pub repo: Arc<dyn VoiceRepository>,
    pub whisper: Arc<dyn WhisperRuntime>,
    pub decoder: Arc<dyn VoiceAudioDecoder>,
    pub registry: VoiceProviderRegistry,
    pub configurator: Arc<dyn ProviderConfigurator>,
    pub catalog: Arc<dyn VoiceModelCatalog>,
    pub output_dir: PathBuf,
}

impl VoiceTriggerService {
    pub(crate) fn set_tts_output_dir(&mut self, path: PathBuf) {
        self.tts_output_dir = path;
    }

    /// Injects a custom monotonic [`VoiceClock`] (e.g. deterministic controlled clock in tests).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn VoiceClock>) -> Self {
        self.clock = clock;
        self
    }

    #[must_use]
    pub fn now(&self) -> Instant {
        self.clock.now()
    }

    pub(crate) fn from_dependencies(deps: VoiceServiceDependencies) -> Self {
        Self {
            repo: deps.repo,
            diagnostic_observer: Arc::default(),
            whisper: deps.whisper,
            decoder: deps.decoder,
            registry: deps.registry,
            configurator: deps.configurator,
            catalog: deps.catalog,
            model_switch: Arc::default(),
            clock: Arc::new(SystemVoiceClock),
            tts_output_dir: deps.output_dir,
            model_manager: Arc::new(Mutex::new(ModelManager::new())),
            runtime: Arc::new(Mutex::new(VoiceRuntime {
                vad_by_speaker: HashMap::new(),
                vad_provider: "earshot".to_owned(),
                wake_word: WakeWordState::new(),
                engine: TriggerEngine::new(),
                orchestrator: VoiceSessionOrchestrator::default(),
            })),
        }
    }
    pub fn sync_commercial_tts_providers(&self) {
        self.configurator
            .configure(self.repo.as_ref(), &self.registry, &self.tts_output_dir);
    }

    /// Applies updated `VoiceSettings` immediately to live runtime components (session concurrency
    /// limits, command listening window, etc.).
    pub fn apply_settings_live(&self, settings: &VoiceSettings) {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if rt.vad_provider != settings.vad_provider {
            rt.vad_by_speaker.clear();
            rt.vad_provider.clone_from(&settings.vad_provider);
        }
        rt.orchestrator
            .set_max_concurrent_sessions(usize::from(settings.max_concurrent_sessions));
        rt.orchestrator
            .set_command_window(clamp_wake_word_timeout(settings.wake_word_timeout_seconds));
    }

    /// Synchronizes the pure-domain `ModelManager` with live disk models and active SQLite settings.
    pub fn sync_model_manager(&self, data_root: &Path) -> AppResult<ModelStorageSummary> {
        let settings = self.repo.get_settings()?;
        let mut mgr = self
            .model_manager
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *mgr = ModelManager::new();
        for (manifest, status) in
            self.catalog
                .inventory(data_root, &settings, self.whisper.as_ref())
        {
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
        let _switch = self
            .model_switch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.sync_model_manager(data_root)?;
        let previous = self.repo.get_settings()?;
        let mut settings = previous.clone();
        let mut mgr = self
            .model_manager
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let switched = mgr.switch_active_model_with_diagnostic(category, model_id, |manifest| {
            match category {
                ProviderCategory::Stt => {
                    self.registry
                        .get_stt(&manifest.provider)
                        .ok_or_else(|| {
                            VoiceError::recoverable("model_manager", "Provider STT não registrado")
                        })?
                        .preload_model(&manifest.id)?;
                    settings.stt_provider.clone_from(&manifest.provider);
                    settings.stt_model.clone_from(&manifest.id);
                }
                ProviderCategory::Tts => {
                    let provider = self.registry.get_tts(&manifest.provider).ok_or_else(|| {
                        VoiceError::recoverable("model_manager", "Provider TTS não registrado")
                    })?;
                    provider.validate_model(&manifest.id)?;
                    provider.invalidate_model(&manifest.id);
                    settings.tts_provider.clone_from(&manifest.provider);
                    settings.tts_model.clone_from(&manifest.id);
                    settings.tts_voice.clone_from(&manifest.id);
                }
                ProviderCategory::Kws => {
                    let detector = self.registry.get_kws(&manifest.provider).ok_or_else(|| {
                        VoiceError::recoverable("model_manager", "Provider KWS não registrado")
                    })?;
                    detector.activate_model(&manifest.id)?;
                    if let Some(word) = detector.model_wake_word(&manifest.id) {
                        settings.wake_word = word;
                    }
                    settings.wake_word_provider.clone_from(&manifest.provider);
                    settings.wake_word_model.clone_from(&manifest.id);
                }
                ProviderCategory::Vad => {
                    self.registry
                        .create_vad(&manifest.provider)
                        .ok_or_else(|| {
                            VoiceError::recoverable("model_manager", "Provider VAD não registrado")
                        })?;
                    settings.vad_provider.clone_from(&manifest.provider);
                }
            }
            self.repo
                .save_settings(&settings)
                .map(|_| ())
                .map_err(|err| {
                    VoiceError::recoverable(
                        &manifest.provider,
                        format!("Falha de persistência ao salvar configuração do modelo: {err}"),
                    )
                    .context("model_manager", Some(&manifest.id), None)
                })
        });
        drop(mgr);
        let record = match switched {
            Ok(record) => record,
            Err(error) => {
                // A failed load may have crashed an FFI process. Restore the prior runtime as well as metadata.
                if category == ProviderCategory::Stt {
                    if let Some(provider) = self.registry.get_stt(&previous.stt_provider)
                        && !provider.is_model_loaded(&previous.stt_model)
                        && let Err(rollback) = provider.preload_model(&previous.stt_model)
                    {
                        self.report_voice_error(&rollback, None);
                    }
                    if settings.stt_provider != previous.stt_provider
                        && let Some(provider) = self.registry.get_stt(&settings.stt_provider)
                    {
                        provider.unload_model();
                    }
                }
                if category == ProviderCategory::Kws
                    && let Some(provider) = self.registry.get_kws(&previous.wake_word_provider)
                    && let Err(rollback) = provider.activate_model(&previous.wake_word_model)
                {
                    self.report_voice_error(&rollback, None);
                }
                self.report_voice_error(&error, None);
                return Err(error.into());
            }
        };
        if category == ProviderCategory::Stt {
            for provider in self.registry.all_stt() {
                if provider.id() != record.manifest.provider {
                    provider.unload_model();
                }
            }
        }
        self.apply_settings_live(&settings);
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
            ProviderCategory::Tts => {
                for provider in self.registry.all_tts() {
                    provider.invalidate_model(model_id);
                }
            }
            ProviderCategory::Vad => {}
        }
    }

    /// Reloads custom `.wav` wake-word templates from `data/models/kws/` across registered KWS providers.
    pub fn activate_kws_model(&self, provider_id: &str, model_id: &str) -> AppResult<()> {
        let provider = self
            .registry
            .get_kws(provider_id)
            .ok_or_else(|| AppError::bad_request("Provider KWS não registrado"))?;
        provider.activate_model(model_id).map_err(|error| {
            self.report_voice_error(&error, None);
            AppError::from(error)
        })
    }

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
        for health in self
            .registry
            .all_stt()
            .iter()
            .map(|p| p.health())
            .chain(self.registry.all_tts().iter().map(|p| p.health()))
            .chain(self.registry.all_kws().iter().map(|p| p.health()))
        {
            self.registry.set_state(
                health.category,
                &health.provider_id,
                health.state,
                health.detail,
                health.last_error,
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
    pub fn whisper(&self) -> &dyn WhisperRuntime {
        self.whisper.as_ref()
    }

    #[must_use]
    pub fn repo(&self) -> &dyn VoiceRepository {
        self.repo.as_ref()
    }

    pub fn synthesize_tts(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        let provider = self
            .registry
            .get_tts(&req.provider)
            .ok_or_else(|| AppError::bad_request("Provider TTS não registrado"))?;
        let result = provider
            .synthesize(&SynthesisRequest {
                text: req.text.clone(),
                provider_id: req.provider.clone(),
                model_id: req.model.clone(),
                voice: req.voice.clone(),
                language: "pt-BR".to_owned(),
                speed: req.speed,
                volume: req.volume,
                speaker_id: None,
            })
            .map_err(AppError::from)?;
        Ok(TtsSynthesisResult {
            wav_path: result.wav_path,
            latency_ms: result.latency_ms,
        })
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
                for fb_provider in self.registry.tts_fallbacks(&primary_provider_id) {
                    let fb_id = fb_provider.id();
                    tracing::warn!(
                        target: "soundbot::voice::tts",
                        primary_provider = %primary_provider_id,
                        fallback_provider = fb_id,
                        error = %primary_err,
                        "primary TTS provider failed; attempting local fallback"
                    );
                    if let Ok(res) = fb_provider
                        .synthesize(&fb_provider.fallback_request(&primary_req))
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
                Err(primary_err)
            }
            Err(err) => Err(err),
        }
    }

    /// Transitions the speaker's `VoiceSessionOrchestrator` session from `Acknowledging`
    /// into `ListeningCommand` right after `"Como posso ajudar?"` finishes playing, opening
    /// the command capture window at `self.clock.now()` so older buffered audio is rejected as stale.
    pub fn on_acknowledgement_finished(
        &self,
        client_id: u16,
        speaker_uid: Option<&str>,
        timeout_seconds: u32,
    ) {
        let source = AudioSource::TeamSpeak {
            client_id,
            user_uid: speaker_uid.map(str::to_owned),
            channel_id: None,
        };
        let _ = self.on_acknowledgement_finished_for_source(&source, None, timeout_seconds);
    }

    /// Transport-agnostic playback completion hook that opens the monotonic command listening
    /// window strictly AFTER greeting playback finishes for `source` (and optional `session_id`).
    ///
    /// Returns `true` if a `ListeningCommand` window was opened, or `false` if the session was
    /// already cancelled, disconnected, or replaced.
    pub fn on_acknowledgement_finished_for_source(
        &self,
        source: &AudioSource,
        session_id: Option<uuid::Uuid>,
        timeout_seconds: u32,
    ) -> bool {
        let selected_stt = self
            .repo
            .get_settings()
            .map_or_default(|settings| settings.stt_provider);
        let now = self.clock.now();
        let window = clamp_wake_word_timeout(timeout_seconds);
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.orchestrator.set_command_window(window);
        let transition = if let Some(id) = session_id {
            rt.orchestrator
                .on_acknowledgement_finished_for_session(source, id, now)
        } else {
            rt.orchestrator.on_acknowledgement_finished(source, now)
        };
        match transition {
            Ok(_) => {
                if let AudioSource::TeamSpeak { client_id, .. } = source {
                    rt.wake_word.activate(*client_id, window);
                }
                true
            }
            Err(SessionTransitionError::NoActiveSession) if session_id.is_none() => {
                // Legacy fallback only when called without an explicit session_id.
                let opened = rt
                    .orchestrator
                    .on_wake_detected(
                        source.clone(),
                        uuid::Uuid::new_v4(),
                        selected_stt,
                        ActivationPolicy::SinglePhrase,
                        false,
                        now,
                    )
                    .is_ok();
                if opened && let AudioSource::TeamSpeak { client_id, .. } = source {
                    rt.wake_word.activate(*client_id, window);
                }
                opened
            }
            Err(_) => false,
        }
    }

    /// Cancels an `Acknowledging` session when greeting TTS synthesis or playback fails or is
    /// cancelled, returning the session to `Idle` without leaving any orphan timeout timer.
    pub fn cancel_acknowledgement(
        &self,
        source: &AudioSource,
        session_id: Option<uuid::Uuid>,
        reason: SessionCloseReason,
    ) -> Option<VoiceSessionSnapshot> {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let closed = rt
            .orchestrator
            .cancel_acknowledgement(source, session_id, reason);
        if closed.is_some()
            && let AudioSource::TeamSpeak { client_id, .. } = source
        {
            rt.wake_word.consume(*client_id);
        }
        closed
    }

    /// Cancels any active session for `source` (e.g. user disconnect or explicit cancellation).
    pub fn cancel_session(
        &self,
        source: &AudioSource,
        reason: SessionCloseReason,
    ) -> Option<VoiceSessionSnapshot> {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let closed = rt.orchestrator.cancel_session(source, reason);
        if let AudioSource::TeamSpeak { client_id, .. } = source {
            rt.wake_word.consume(*client_id);
        }
        closed
    }

    /// Clears all `TeamSpeak` sessions and VAD buffers when the `TeamSpeak` transport disconnects,
    /// ensuring zero orphan timers or stuck sessions while preserving non-`TeamSpeak` sessions.
    pub fn on_teamspeak_disconnected(&self) -> Vec<VoiceSessionSnapshot> {
        let closed = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let closed = rt.orchestrator.clear_teamspeak_sessions();
            rt.wake_word.clear();
            for vad in rt.vad_by_speaker.values_mut() {
                vad.provider.reset();
            }
            closed
        };
        self.decoder.reset();
        closed
    }

    /// Returns the earliest monotonic deadline among active `ListeningCommand` sessions.
    #[must_use]
    pub fn next_session_deadline(&self) -> Option<Instant> {
        self.runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .orchestrator
            .next_deadline()
    }

    /// Expires all `ListeningCommand` sessions whose monotonic deadline has elapsed at
    /// `self.clock.now()`, returning each expired session together with its configured fallback
    /// TTS text (emitted exactly once per expired session).
    pub fn expire_due_sessions(&self) -> AppResult<Vec<ExpiredVoiceSession>> {
        let now = self.clock.now();
        let expired = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let list = rt.orchestrator.sweep_expired(now);
            for snap in &list {
                if let AudioSource::TeamSpeak { client_id, .. } = snap.source {
                    rt.wake_word.consume(client_id);
                }
            }
            list
        };
        if expired.is_empty() {
            return Ok(Vec::new());
        }
        let settings = self.repo.get_settings()?;
        let fallback_text = {
            let trimmed = settings.unrecognized_response_tts.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let mut results = Vec::with_capacity(expired.len());
        for session in expired {
            if let Err(err) = self.repo.record_history(&NewVoiceHistoryEntry {
                trigger_id: None,
                trigger_name: "Ignorado".to_owned(),
                phrase_matched: "timeout_comando".to_owned(),
                spoken_text: None,
                action: None,
                status: VoiceHistoryStatus::Ignored,
                confidence: 0.0,
                latency_ms: 0,
                error: None,
            }) {
                tracing::warn!(
                    target: "soundbot::voice::session",
                    session_id = %session.session_id,
                    error = %err,
                    "failed to record command timeout history"
                );
            }
            results.push(ExpiredVoiceSession {
                session,
                fallback_text: fallback_text.clone(),
            });
        }
        Ok(results)
    }

    /// Extends the active wake-word command window for `client_id` (e.g., right after
    /// finishing the spoken `"Como posso ajudar?"` prompt).
    pub fn renew_wake_word_window(&self, client_id: u16, timeout_seconds: u32) {
        self.on_acknowledgement_finished(client_id, None, timeout_seconds);
    }

    /// Resets per-speaker VAD buffers (called after the bot finishes speaking TTS so no
    /// residual microphone echo frames carry over into the next command).
    pub fn clear_vad_buffers(&self) {
        self.decoder.reset();
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for vad in rt.vad_by_speaker.values_mut() {
            vad.provider.reset();
        }
    }

    pub fn providers(&self) -> Vec<VoiceProvider> {
        self.refresh_provider_health()
            .into_iter()
            .filter(|h| matches!(h.category, ProviderCategory::Stt | ProviderCategory::Tts))
            .map(|h| VoiceProvider {
                id: h.provider_id,
                name: h.display_name,
                kind: if h.category == ProviderCategory::Stt {
                    "stt"
                } else {
                    "tts"
                }
                .to_owned(),
                available: !matches!(
                    h.state,
                    ProviderLifecycleState::Unavailable
                        | ProviderLifecycleState::Failed
                        | ProviderLifecycleState::Registered
                ),
                latency_ms: h.latency_ms,
                error: h.last_error,
            })
            .collect()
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

        let kws_id = settings.wake_word_provider.trim();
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

        self.apply_settings_live(&settings);
        let utterances =
            self.segment_pcm_frames_at(frame.speaker_id, &frame.samples, self.clock.now());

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
                &pcm.samples_i16,
                pcm.captured_at,
            )?);
        }
        Ok(outcomes)
    }

    /// Segments incoming 16 kHz mono PCM samples for `speaker_id` using Earshot 2.x neural VAD
    /// without touching SQLite or running STT. Safe to invoke on the fast audio ingress loop.
    pub fn segment_pcm_samples(&self, speaker_id: u16, samples: &[i16]) -> Vec<Vec<i16>> {
        self.segment_pcm_frames_at(speaker_id, samples, self.clock.now())
            .into_iter()
            .map(|frame| frame.samples_i16)
            .collect()
    }

    pub fn segment_pcm_frames_at(
        &self,
        speaker_id: u16,
        samples: &[i16],
        captured_at: Instant,
    ) -> Vec<AudioFrame> {
        let mut runtime = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = self.clock.now();
        if !runtime.vad_by_speaker.contains_key(&speaker_id) {
            if runtime.vad_by_speaker.len() >= 32 {
                runtime.vad_by_speaker.retain(|_, slot| {
                    now.saturating_duration_since(slot.last_seen) < Duration::from_secs(30)
                });
                if runtime.vad_by_speaker.len() >= 32 {
                    return Vec::new();
                }
            }
            let Some(provider) = self.registry.create_vad(&runtime.vad_provider) else {
                return Vec::new();
            };
            runtime.vad_by_speaker.insert(
                speaker_id,
                VoiceVadSlot {
                    provider,
                    last_seen: now,
                },
            );
        }
        let Some(slot) = runtime.vad_by_speaker.get_mut(&speaker_id) else {
            return Vec::new();
        };
        slot.last_seen = now;
        slot.provider.push_frame(&AudioFrame::canonical_16k(
            voice_source(speaker_id),
            captured_at,
            samples.to_vec(),
        ))
    }

    pub fn flush_vad_frame(&self, speaker_id: u16) -> Option<AudioFrame> {
        self.runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .vad_by_speaker
            .get_mut(&speaker_id)
            .and_then(|slot| {
                slot.provider
                    .flush(&voice_source(speaker_id), Instant::now())
            })
    }

    /// Flushes buffered speech while preserving compatibility with PCM consumers.
    pub fn flush_vad_utterance(&self, speaker_id: u16) -> Option<Vec<i16>> {
        self.flush_vad_frame(speaker_id)
            .map(|frame| frame.samples_i16)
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
            self.clock.now(),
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

        let Some(utterance) = self.flush_vad_frame(client_id) else {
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
            &utterance.samples_i16,
            utterance.captured_at,
        )
    }

    #[allow(clippy::too_many_lines)]
    fn process_utterance_at(
        &self,
        settings: &VoiceSettings,
        triggers: &[crate::domain::voice::configuration::VoiceTrigger],
        frame: &VoicePcmFrame,
        pcm: &[i16],
        captured_at: std::time::Instant,
    ) -> AppResult<Vec<LiveVoiceOutcome>> {
        let now = self.clock.now();
        let dev_log = is_dev_voice_logging();
        let utterance_ms =
            (pcm.len() * 1000) / usize::try_from(VOICE_SAMPLE_RATE_HZ).unwrap_or(16_000);
        let source = AudioSource::TeamSpeak {
            client_id: frame.speaker_id,
            user_uid: frame.speaker_uid.clone(),
            channel_id: None,
        };
        let audio_frame = AudioFrame::canonical_16k(source.clone(), captured_at, pcm.to_vec());

        // Sync orchestrator command window, expire any due sessions deterministically,
        // and check session state for this speaker/origin.
        let (session_state, self_expired) = {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.orchestrator
                .set_command_window(clamp_wake_word_timeout(settings.wake_word_timeout_seconds));
            let expired = rt.orchestrator.sweep_expired(now);
            let mut self_expired = false;
            for snap in &expired {
                if let AudioSource::TeamSpeak { client_id, .. } = snap.source {
                    rt.wake_word.consume(client_id);
                }
                if snap.source.isolation_key() == source.isolation_key() {
                    self_expired = true;
                }
            }
            (rt.orchestrator.state_for(&source), self_expired)
        };

        if self_expired {
            let _ = self.repo.record_history(&NewVoiceHistoryEntry {
                trigger_id: None,
                trigger_name: "Ignorado".to_owned(),
                phrase_matched: "timeout_comando".to_owned(),
                spoken_text: None,
                action: None,
                status: VoiceHistoryStatus::Ignored,
                confidence: 0.0,
                latency_ms: 0,
                error: None,
            });
            let mut outcomes = vec![LiveVoiceOutcome::Rejected(
                TriggerRejection::WakeWordMissing,
            )];
            let fallback = settings.unrecognized_response_tts.trim();
            if !fallback.is_empty() {
                outcomes.push(LiveVoiceOutcome::SpeakFallback {
                    text: fallback.to_owned(),
                });
            }
            return Ok(outcomes);
        }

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
        let active_session_id: uuid::Uuid;

        if wake_already_active {
            // Active ListeningCommand session: validate freshness (reject stale audio captured
            // before acknowledgement finished!) and transition ListeningCommand -> Transcribing.
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match rt.orchestrator.begin_transcribing(&audio_frame, now) {
                Ok(snap) => {
                    active_session_id = snap.session_id;
                }
                Err(SessionTransitionError::StaleAudio) => {
                    tracing::debug!(
                        target: "soundbot::voice::session",
                        speaker_id = frame.speaker_id,
                        "discarding stale audio captured before listening window opened"
                    );
                    return Ok(Vec::new());
                }
                Err(SessionTransitionError::SessionExpired) => {
                    rt.wake_word.consume(frame.speaker_id);
                    drop(rt);
                    let mut outcomes = vec![LiveVoiceOutcome::Rejected(
                        TriggerRejection::WakeWordMissing,
                    )];
                    let fallback = settings.unrecognized_response_tts.trim();
                    if !fallback.is_empty() {
                        outcomes.push(LiveVoiceOutcome::SpeakFallback {
                            text: fallback.to_owned(),
                        });
                    }
                    return Ok(outcomes);
                }
                Err(_) => return Ok(Vec::new()),
            }
        } else {
            if settings.wake_word.trim().is_empty() {
                return Ok(vec![LiveVoiceOutcome::Rejected(
                    TriggerRejection::WakeWordMissing,
                )]);
            }
            let kws_id = settings.wake_word_provider.trim();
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
            let wake_snap = match rt.orchestrator.on_wake_detected(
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
            ) {
                Ok(snap) => snap,
                Err(err) => {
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
            };
            if isolated_only {
                // Isolated wake word: enter Acknowledging, speak "Como posso ajudar?", do NOT run STT yet.
                return Ok(vec![LiveVoiceOutcome::WakeWordDetected {
                    confidence: conf,
                    session_id: wake_snap.session_id,
                }]);
            }
            // Single-phrase with command text: immediately transition ListeningCommand -> Transcribing.
            match rt.orchestrator.begin_transcribing(&audio_frame, now) {
                Ok(snap) => {
                    active_session_id = snap.session_id;
                }
                Err(err) => {
                    tracing::debug!(
                        target: "soundbot::voice::session",
                        speaker_id = frame.speaker_id,
                        ?err,
                        "single-phrase transition to Transcribing rejected"
                    );
                    return Ok(Vec::new());
                }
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
                    let mut rt = self
                        .runtime
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let _ = rt.orchestrator.finish_session_for_id(
                        &source,
                        active_session_id,
                        SessionCloseReason::Error(error.message.clone()),
                        self.clock.now(),
                    );
                    rt.wake_word.consume(frame.speaker_id);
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
                let mut rt = self
                    .runtime
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let _ = rt.orchestrator.finish_session_for_id(
                    &source,
                    active_session_id,
                    SessionCloseReason::Error(error.message.clone()),
                    self.clock.now(),
                );
                rt.wake_word.consume(frame.speaker_id);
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
                if rt
                    .orchestrator
                    .begin_executing_for_session(&source, active_session_id)
                    .is_err()
                {
                    // Late STT result from a cancelled, expired, or replaced session: discard safely.
                    return Ok(Vec::new());
                }
                let _ = rt.orchestrator.finish_session_for_id(
                    &source,
                    active_session_id,
                    SessionCloseReason::Completed,
                    self.clock.now(),
                );
                rt.wake_word.consume(frame.speaker_id);
            }
            res
        };

        match eval {
            Ok(matched) => {
                let mut outcomes = Vec::with_capacity(2);
                if let Some(conf) = wake_confidence {
                    outcomes.push(LiveVoiceOutcome::WakeWordDetected {
                        confidence: conf,
                        session_id: active_session_id,
                    });
                }
                outcomes.push(LiveVoiceOutcome::Matched(Box::new(matched)));
                Ok(outcomes)
            }
            Err(TriggerRejection::EmptyUtterance) => {
                let closed = {
                    let mut rt = self
                        .runtime
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let closed = rt.orchestrator.finish_session_for_id(
                        &source,
                        active_session_id,
                        SessionCloseReason::NoCommandMatched,
                        self.clock.now(),
                    );
                    if closed.is_ok() {
                        rt.wake_word.consume(frame.speaker_id);
                    }
                    closed.is_ok()
                };
                if !closed {
                    // Late empty STT result for an already-closed session: discard safely.
                    return Ok(Vec::new());
                }
                let mut outcomes =
                    vec![LiveVoiceOutcome::Rejected(TriggerRejection::EmptyUtterance)];
                if wake_already_active {
                    let fallback = settings.unrecognized_response_tts.trim();
                    if !fallback.is_empty() {
                        outcomes.push(LiveVoiceOutcome::SpeakFallback {
                            text: fallback.to_owned(),
                        });
                    }
                }
                Ok(outcomes)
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

                let closed = {
                    let mut rt = self
                        .runtime
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let closed = rt.orchestrator.finish_session_for_id(
                        &source,
                        active_session_id,
                        SessionCloseReason::NoCommandMatched,
                        self.clock.now(),
                    );
                    if closed.is_ok() {
                        rt.wake_word.consume(frame.speaker_id);
                    }
                    closed.is_ok()
                };
                if !closed {
                    // Late unmatched STT result for an already-closed session: discard safely.
                    return Ok(Vec::new());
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

mod listener;

fn voice_source(client_id: u16) -> AudioSource {
    AudioSource::TeamSpeak {
        channel_id: None,
        client_id,
        user_uid: None,
    }
}

#[cfg(test)]
mod runtime_tests;
