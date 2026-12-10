use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::actions::{ActionDispatcher, spoken_error_for_action};
use crate::domain::voice::engine::{
    ActivationPolicy, ProviderCapabilities, ProviderCategory, ProviderHealth,
    ProviderLifecycleState, VoiceProviderRegistry, VoiceSessionOrchestrator, VoiceSessionSnapshot,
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
use crate::domain::voice::vad::EarshotVadSegmenter;
use crate::domain::voice::vosk::{VoskRecognizer, build_restricted_grammar};
use crate::domain::voice::wake_word::{VoskWakeWordDetector, WakeWordState};
use crate::domain::voice::whisper::{
    DEFAULT_WHISPER_TIMEOUT_MS, WhisperRecognizer, WhisperTranscribeOptions,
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

struct VoiceRuntime {
    vad_by_speaker: HashMap<u16, EarshotVadSegmenter>,
    wake_word: WakeWordState,
    engine: TriggerEngine,
    orchestrator: VoiceSessionOrchestrator,
}

/// Central orchestrator for offline Voice Triggers (Earshot VAD + Wake Word KWS +
/// Command STT Vosk/Whisper + Trigger Engine + Local TTS + SQLite persistence).
#[derive(Clone)]
pub struct VoiceTriggerService {
    repo: VoiceTriggersRepository,
    recognizer: Arc<dyn SpeechRecognizer>,
    whisper: Arc<WhisperRecognizer>,
    tts: Arc<dyn LocalTtsSynthesizer>,
    decoder: Arc<dyn VoiceAudioDecoder>,
    registry: VoiceProviderRegistry,
    runtime: Arc<Mutex<VoiceRuntime>>,
}

impl VoiceTriggerService {
    #[must_use]
    pub fn new(db: Database, data_root: &Path) -> Self {
        Self::with_whisper_and_adapters(
            db,
            Arc::new(VoskRecognizer::from_env(data_root)),
            Arc::new(WhisperRecognizer::from_env(data_root)),
            Arc::new(LocalTtsService::from_env(data_root)),
            Arc::new(StreamforgeVoiceAudioDecoder::new()),
        )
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
        registry.register_kws(Arc::new(VoskWakeWordDetector::new(recognizer.clone())));
        registry.register_metadata(
            ProviderCategory::Stt,
            "whisper",
            "Whisper.cpp Offline STT",
            ProviderCapabilities {
                offline: true,
                streaming: false,
                supports_custom_models: true,
                commercial_opt_in: false,
                languages: vec!["auto".to_owned(), "pt".to_owned(), "en".to_owned()],
                sample_rates_hz: vec![16_000],
            },
        );
        registry.register_metadata(
            ProviderCategory::Stt,
            "vosk",
            "Vosk Offline STT",
            ProviderCapabilities {
                offline: true,
                streaming: false,
                supports_custom_models: true,
                commercial_opt_in: false,
                languages: vec!["pt-BR".to_owned()],
                sample_rates_hz: vec![16_000],
            },
        );
        registry.register_metadata(
            ProviderCategory::Tts,
            "piper",
            "Piper Neural TTS (Offline)",
            ProviderCapabilities {
                offline: true,
                streaming: false,
                supports_custom_models: true,
                commercial_opt_in: false,
                languages: vec!["pt-BR".to_owned(), "en".to_owned()],
                sample_rates_hz: vec![22_050],
            },
        );
        registry.register_metadata(
            ProviderCategory::Tts,
            "espeak_ng",
            "eSpeak NG (Offline Fallback)",
            ProviderCapabilities {
                offline: true,
                streaming: false,
                supports_custom_models: false,
                commercial_opt_in: false,
                languages: vec!["pt-BR".to_owned(), "en".to_owned()],
                sample_rates_hz: vec![22_050],
            },
        );

        Self {
            repo: VoiceTriggersRepository::new(db),
            recognizer,
            whisper,
            tts,
            decoder,
            registry,
            runtime: Arc::new(Mutex::new(VoiceRuntime {
                vad_by_speaker: HashMap::new(),
                wake_word: WakeWordState::new(),
                engine: TriggerEngine::new(),
                orchestrator: VoiceSessionOrchestrator::default(),
            })),
        }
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
        match provider.trim().to_ascii_lowercase().as_str() {
            "whisper" => self.whisper.transcribe_pcm(
                pcm_16k_mono,
                &WhisperTranscribeOptions {
                    model_id: model.to_owned(),
                    language: language.to_owned(),
                    threads: threads.clamp(1, 8),
                    timeout_ms: DEFAULT_WHISPER_TIMEOUT_MS,
                    initial_prompt: Some(
                        "tocar música, pausar, retomar, pular, parar, volume, vídeo".to_owned(),
                    ),
                },
            ),
            "vosk" => self.recognizer.recognize_free(pcm_16k_mono),
            other => Err(AppError::bad_request(format!(
                "Provider STT '{other}' não suportado (use 'whisper' ou 'vosk')"
            ))),
        }
    }

    /// Synthesizes `text` using the configured local offline TTS provider, automatically
    /// falling back to `espeak-ng` if Piper is configured without a local `.onnx` voice model.
    pub fn synthesize_tts_with_fallback(
        &self,
        text: &str,
        settings: &VoiceSettings,
    ) -> AppResult<TtsSynthesisResult> {
        let primary = TtsSynthesisRequest {
            text: text.to_owned(),
            provider: settings.tts_provider.clone(),
            model: settings.tts_model.clone(),
            voice: settings.tts_voice.clone(),
            speed: settings.tts_speed,
            volume: settings.tts_volume,
        };
        match self.tts.synthesize(&primary) {
            Ok(res) => Ok(res),
            Err(primary_err)
                if settings.tts_fallback_enabled
                    && settings.tts_provider.eq_ignore_ascii_case("piper") =>
            {
                tracing::warn!(
                    target: "soundbot::voice::tts",
                    primary_provider = %settings.tts_provider,
                    fallback_provider = "espeak-ng",
                    error = %primary_err,
                    "primary TTS provider failed; falling back to espeak-ng"
                );
                let fallback = TtsSynthesisRequest {
                    text: text.to_owned(),
                    provider: "espeak-ng".to_owned(),
                    model: "espeak-ng".to_owned(),
                    voice: "pt-br".to_owned(),
                    speed: settings.tts_speed,
                    volume: settings.tts_volume,
                };
                self.tts.synthesize(&fallback).map_err(|_| primary_err)
            }
            Err(err) => Err(err),
        }
    }

    /// Extends the active wake-word command window for `client_id` (e.g., right after
    /// finishing the spoken `"Como posso ajudar?"` prompt).
    pub fn renew_wake_word_window(&self, client_id: u16, timeout_seconds: u32) {
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.wake_word.activate(
            client_id,
            Duration::from_secs(u64::from(timeout_seconds.max(1))),
        );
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

        let wake_probe = self.recognizer.probe();
        if !wake_probe.available {
            return Ok(VoiceRecognitionStatus {
                state: "unavailable".to_owned(),
                detail: wake_probe.error.unwrap_or_else(|| {
                    "Reconhecedor Vosk offline indisponível para Wake Word no ambiente atual."
                        .to_owned()
                }),
                last_recognized_at,
            });
        }

        if settings.stt_provider == "whisper" {
            let whisper_probe = self.whisper.probe(&settings.stt_model);
            if !whisper_probe.available {
                return Ok(VoiceRecognitionStatus {
                    state: "unavailable".to_owned(),
                    detail: whisper_probe.error.unwrap_or_else(|| {
                        "Modelo Whisper offline indisponível no ambiente atual.".to_owned()
                    }),
                    last_recognized_at,
                });
            }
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

        let detail = if settings.stt_provider == "whisper" {
            format!(
                "Wake Word Vosk + Comando Whisper offline ({}, idioma {}, {} threads).",
                settings.stt_model, settings.language, settings.whisper_threads
            )
        } else {
            let mode_label = match settings.recognition_mode {
                VoiceRecognitionMode::Restricted => "gramática restrita",
                VoiceRecognitionMode::Free => "reconhecimento livre",
            };
            format!(
                "Reconhecimento offline ativo com Vosk ({}, {mode_label}).",
                settings.stt_model
            )
        };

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
            outcomes.extend(self.process_utterance(&settings, &triggers, frame, &pcm)?);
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
    /// Vosk/Whisper STT, and `TriggerEngine`. Must run on a blocking worker thread.
    pub fn evaluate_segmented_utterance(
        &self,
        client_id: u16,
        speaker_uid: Option<String>,
        speaker_name: Option<String>,
        speaker_roles: Vec<String>,
        pcm: &[i16],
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
        self.process_utterance(&settings, &triggers, &frame, pcm)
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
        self.process_utterance(&settings, &triggers, &frame, &pcm)
    }

    #[allow(clippy::too_many_lines)]
    fn process_utterance(
        &self,
        settings: &VoiceSettings,
        triggers: &[crate::infrastructure::repositories::voice_triggers::VoiceTrigger],
        frame: &VoicePcmFrame,
        pcm: &[i16],
    ) -> AppResult<Vec<LiveVoiceOutcome>> {
        let dev_log = is_dev_voice_logging();
        let utterance_ms =
            (pcm.len() * 1000) / usize::try_from(VOICE_SAMPLE_RATE_HZ).unwrap_or(16_000);
        let wake_already_active = {
            let rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.wake_word.is_active(frame.speaker_id)
        };
        if dev_log {
            tracing::info!(
                speaker_id = frame.speaker_id,
                utterance_ms,
                wake_already_active,
                stt_provider = %settings.stt_provider,
                stt_model = %settings.stt_model,
                timeout_s = settings.wake_word_timeout_seconds,
                "[DEV][VOICE] utterance recebida do VAD"
            );
        }

        // Step 1: If no active wake-word window, check wake word via restricted recognition first.
        let policy = if settings.activation_policy == "single_phrase" {
            ActivationPolicy::SinglePhrase
        } else {
            ActivationPolicy::Isolated
        };
        let wake_check = if !wake_already_active && !settings.wake_word.trim().is_empty() {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Some(rt.wake_word.detect_in_pcm_with_policy(
                self.recognizer.as_ref(),
                frame.speaker_id,
                pcm,
                &settings.wake_word,
                settings.wake_word_sensitivity,
                settings.wake_word_timeout_seconds,
                policy,
            )?)
        } else {
            None
        };

        let wake_just_detected = wake_check.as_ref().is_some_and(|w| w.detected);
        let wake_active = wake_already_active || wake_just_detected;
        if !wake_active {
            // Never execute commands or persist casual channel speech without wake word activation.
            return Ok(vec![LiveVoiceOutcome::Rejected(
                TriggerRejection::WakeWordMissing,
            )]);
        }
        let has_enabled_pattern_trigger = triggers
            .iter()
            .any(|t| t.enabled && t.match_type == VoiceMatchType::Pattern);

        // Step 2: Run command recognition via Whisper (on-demand after wake word only)
        // or Vosk (restricted default / free optional).
        let mut hyp = if settings.stt_provider == "whisper" {
            self.whisper.transcribe_pcm(
                pcm,
                &WhisperTranscribeOptions {
                    model_id: settings.stt_model.clone(),
                    language: settings.language.clone(),
                    threads: settings.whisper_threads,
                    timeout_ms: DEFAULT_WHISPER_TIMEOUT_MS,
                    // Hardened prompt: NEVER include the wake word here so Whisper does not
                    // hallucinate the wake word during command transcription.
                    initial_prompt: Some(
                        "tocar música, pausar, retomar, pular, parar, volume, vídeo".to_owned(),
                    ),
                },
            )?
        } else {
            match settings.recognition_mode {
                VoiceRecognitionMode::Restricted => {
                    let grammar = build_restricted_grammar(&settings.wake_word, triggers);
                    self.recognizer.recognize_restricted(pcm, &grammar)?
                }
                VoiceRecognitionMode::Free => self.recognizer.recognize_free(pcm)?,
            }
        };

        // When Vosk restricted grammar encounters out-of-vocabulary tokens (e.g. open-ended `{query}`
        // like "Daft Punk") after a confirmed wake word and a pattern trigger is enabled,
        // run a targeted offline Vosk free-recognition pass on this utterance.
        if settings.stt_provider == "vosk"
            && settings.recognition_mode == VoiceRecognitionMode::Restricted
            && wake_active
            && has_enabled_pattern_trigger
            && hyp.text.contains("[unk]")
            && let Ok(free_hyp) = self.recognizer.recognize_free(pcm)
            && !free_hyp.text.trim().is_empty()
        {
            hyp = free_hyp;
        }

        if dev_log {
            tracing::info!(
                speaker_id = frame.speaker_id,
                wake_active,
                wake_just_detected,
                stt_provider = %settings.stt_provider,
                latency_ms = hyp.latency_ms,
                confidence = hyp.confidence,
                transcript = %hyp.text,
                "[DEV][VOICE] transcrição STT concluída"
            );
        }

        // If the speaker only said the wake word, speak "Como posso ajudar?" and keep the
        // window open for the follow-up command.
        if let Some(ref wake) = wake_check
            && wake.detected
        {
            let (_, after_wake) = crate::domain::voice::wake_word::strip_wake_word_prefix(
                &hyp.text,
                &settings.wake_word,
            );
            if after_wake.is_empty() {
                return Ok(vec![LiveVoiceOutcome::WakeWordDetected {
                    confidence: wake.confidence,
                }]);
            }
        }

        let ctx = TriggerEvaluationContext {
            raw_text: hyp.text.clone(),
            confidence: hyp.confidence,
            wake_word_active: wake_active,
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
                rt.wake_word.consume(frame.speaker_id);
            }
            res
        };

        match eval {
            Ok(matched) => {
                let mut outcomes = Vec::with_capacity(2);
                if let Some(ref wake) = wake_check
                    && wake.detected
                {
                    outcomes.push(LiveVoiceOutcome::WakeWordDetected {
                        confidence: wake.confidence,
                    });
                }
                outcomes.push(LiveVoiceOutcome::Matched(Box::new(matched)));
                Ok(outcomes)
            }
            Err(TriggerRejection::EmptyUtterance) => {
                // Do not flood unified history with empty noise frames.
                Ok(vec![LiveVoiceOutcome::Rejected(
                    TriggerRejection::EmptyUtterance,
                )])
            }
            Err(rejection) => {
                let fallback_text = if wake_active {
                    match &rejection {
                        TriggerRejection::PermissionDenied { .. } if settings.tts_enabled => {
                            Some("Você não possui permissão para executar esse comando.".to_owned())
                        }
                        TriggerRejection::NoMatch | TriggerRejection::LowConfidence { .. }
                            if !settings.unrecognized_response_tts.trim().is_empty() =>
                        {
                            Some(settings.unrecognized_response_tts.trim().to_owned())
                        }
                        _ => None,
                    }
                } else {
                    None
                };

                if fallback_text.is_some() {
                    let mut rt = self
                        .runtime
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    rt.wake_word.consume(frame.speaker_id);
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
    let tts_res = tokio::task::spawn_blocking(move || {
        voice_for_tts.synthesize_tts_with_fallback(&owned_text, &settings_for_tts)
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
