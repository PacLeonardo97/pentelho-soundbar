use crate::domain::voice::configuration::{VoiceRepository, VoiceSettings};
use crate::domain::voice::engine::{
    AudioFormat, ModelLifecycleStatus, ModelManifest, ProviderCapabilities, ProviderCategory,
    ProviderHealth, ProviderLifecycleState, SynthesisRequest, SynthesisResult, TtsProvider,
    VoiceError, VoiceProviderRegistry,
};
use crate::domain::voice::kws_native::NativeAcousticKwsDetector;
use crate::domain::voice::models::{
    list_voice_models_with_runtime, models_root_dir, piper_models_dir, whisper_models_dir,
};
use crate::domain::voice::ports::{
    DEFAULT_WHISPER_MODEL, LocalTtsSynthesizer, ProviderConfigurator, SpeechRecognizer,
    TtsSynthesisRequest, VoiceAudioDecoder, VoiceModelCatalog, WhisperRuntime,
};
use crate::domain::voice::service::{VoiceServiceDependencies, VoiceTriggerService};
use crate::domain::voice::streamforge_adapter::StreamforgeVoiceAudioDecoder;
use crate::domain::voice::tts::LocalTtsService;
use crate::domain::voice::tts_commercial::{
    CommercialTtsAdapter, CommercialTtsConfig, CommercialTtsKind,
};
use crate::domain::voice::vad::EarshotVadSegmenter;
use crate::domain::voice::vosk::{VoskRecognizer, VoskSttProvider};
use crate::domain::voice::wake_word::VoskWakeWordDetector;
use crate::domain::voice::whisper::{WhisperRecognizer, WhisperSttProvider};
use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::voice_triggers::VoiceTriggersRepository;
use std::path::Path;
use std::sync::Arc;
struct LocalTtsProviderAdapter {
    provider_id: &'static str,
    display_name: &'static str,
    supports_custom_models: bool,
    tts: Arc<dyn LocalTtsSynthesizer>,
}

impl TtsProvider for LocalTtsProviderAdapter {
    fn fallback_request(&self, primary: &SynthesisRequest) -> SynthesisRequest {
        let mut request = primary.clone();
        self.provider_id.clone_into(&mut request.provider_id);
        let (model, voice) = if self.provider_id == "piper" {
            ("pt_BR-faber-medium", "pt_BR-faber-medium")
        } else {
            ("espeak-ng", "pt-br")
        };
        model.clone_into(&mut request.model_id);
        voice.clone_into(&mut request.voice);
        request
    }

    fn validate_model(&self, model_id: &str) -> Result<(), VoiceError> {
        self.tts
            .validate_model(self.provider_id, model_id)
            .map_err(|err| err.into_voice_error(self.provider_id, "tts", Some(model_id), None))
    }
    fn invalidate_model(&self, model_id: &str) {
        self.tts.invalidate_model(model_id);
    }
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
                ProviderLifecycleState::Initialized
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
        svc.set_tts_output_dir(data_root.join("tts-cache"));
        let native_kws = Arc::new(NativeAcousticKwsDetector::from_env(data_root));
        svc.provider_registry().register_kws(native_kws);
        svc.sync_commercial_tts_providers();
        if let Ok(settings) = svc.repo().get_settings() {
            svc.apply_settings_live(&settings);
            if settings.enabled {
                let _ =
                    svc.activate_kws_model(&settings.wake_word_provider, &settings.wake_word_model);
            }
        }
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
        registry.register_kws_alias("vosk", "vosk_kws");
        registry.register_kws_alias("", "vosk_kws");
        registry.set_tts_fallback_order(vec!["piper".to_owned(), "espeak-ng".to_owned()]);
        let native_kws = Arc::new(NativeAcousticKwsDetector::with_templates(Vec::new()));
        registry.register_kws(native_kws.clone());
        registry.register_kws(Arc::new(VoskWakeWordDetector::new(recognizer.clone())));
        registry.register_stt(Arc::new(WhisperSttProvider::new(
            whisper.clone(),
            DEFAULT_WHISPER_MODEL,
        )));
        registry.register_stt(Arc::new(VoskSttProvider::new(recognizer)));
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
            tts,
        }));

        registry.register_vad(|| Box::new(EarshotVadSegmenter::default()));
        registry
            .register_vad(|| Box::new(crate::domain::voice::vad::EnergyVadSegmenter::default()));
        let svc = Self::from_dependencies(VoiceServiceDependencies {
            repo: Arc::new(VoiceTriggersRepository::new(db)),
            whisper,
            decoder,
            registry,
            configurator: Arc::new(RemoteTtsConfigurator),
            catalog: Arc::new(LocalModelCatalog),
            output_dir: std::env::temp_dir().join("soundbot-remote-tts"),
        });
        svc.sync_commercial_tts_providers();
        svc
    }
}

struct RemoteTtsConfigurator;
impl ProviderConfigurator for RemoteTtsConfigurator {
    fn configure(
        &self,
        repository: &dyn VoiceRepository,
        registry: &VoiceProviderRegistry,
        output_dir: &Path,
    ) {
        for kind in [
            CommercialTtsKind::ElevenLabs,
            CommercialTtsKind::AzureSpeech,
            CommercialTtsKind::AmazonPolly,
            CommercialTtsKind::CustomRemote,
        ] {
            let adapter = match repository.get_provider_config("tts", kind.id()) {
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
                .with_output_dir(output_dir.to_owned()),
                _ => CommercialTtsAdapter::disabled(kind).with_output_dir(output_dir.to_owned()),
            };
            registry.register_tts(Arc::new(adapter));
        }
    }
}

struct LocalModelCatalog;
impl VoiceModelCatalog for LocalModelCatalog {
    fn inventory(
        &self,
        data_root: &Path,
        settings: &VoiceSettings,
        whisper: &dyn WhisperRuntime,
    ) -> Vec<(ModelManifest, ModelLifecycleStatus)> {
        let live_models = list_voice_models_with_runtime(data_root, settings, whisper);
        let mut records = Vec::new();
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
            records.push((manifest, status));
        }

        records
    }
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
