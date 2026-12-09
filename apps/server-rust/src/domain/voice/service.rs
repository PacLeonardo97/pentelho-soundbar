use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::actions::{ActionDispatcher, spoken_error_for_action};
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
use crate::domain::voice::vad::WebRtcVadSegmenter;
use crate::domain::voice::vosk::{VoskRecognizer, build_restricted_grammar};
use crate::domain::voice::wake_word::WakeWordState;
use crate::domain::voice::whisper::{
    DEFAULT_WHISPER_TIMEOUT_MS, WhisperRecognizer, WhisperTranscribeOptions,
};
use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::voice_triggers::{
    NewVoiceHistoryEntry, VoiceActionParameters, VoiceHistoryStatus, VoiceMatchType,
    VoiceRecognitionMode, VoiceSettings, VoiceTriggersRepository,
};
use crate::shared::error::AppResult;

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
    vad_by_speaker: HashMap<u16, WebRtcVadSegmenter>,
    wake_word: WakeWordState,
    engine: TriggerEngine,
}

/// Central orchestrator for offline Voice Triggers (WebRTC VAD + Wake Word Vosk +
/// Command STT Vosk/Whisper + Trigger Engine + Local TTS + SQLite persistence).
#[derive(Clone)]
pub struct VoiceTriggerService {
    repo: VoiceTriggersRepository,
    recognizer: Arc<dyn SpeechRecognizer>,
    whisper: Arc<WhisperRecognizer>,
    tts: Arc<dyn LocalTtsSynthesizer>,
    decoder: Arc<dyn VoiceAudioDecoder>,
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

    /// Spawns the bounded live `TeamSpeak` `PT_VOICE` -> `StreamForge` Opus->PCM16k ->
    /// WebRTC VAD -> Wake Word -> Vosk -> `TriggerEngine` -> `ActionDispatcher` pipeline.
    #[allow(clippy::too_many_lines)]
    pub fn spawn_teamspeak_voice_listener(state: AppState) {
        let (voice_tx, mut voice_rx) = tokio::sync::mpsc::channel::<RawTeamspeakVoicePacket>(128);
        state.teamspeak.set_voice_sender(voice_tx);
        let decoder = StreamforgeVoiceAudioDecoder::new();

        tokio::spawn(async move {
            while let Some(packet) = voice_rx.recv().await {
                if is_bot_speaking() {
                    // Discard echo / feedback packets while the bot itself is speaking TTS.
                    continue;
                }
                let Ok(settings) = state.voice.repo().get_settings() else {
                    continue;
                };
                if !settings.enabled {
                    continue;
                }

                let end_of_speech = packet.opus_payload.is_empty();
                let pcm_opt = match decoder.ingest_packet(&packet).await {
                    Ok(samples) => samples,
                    Err(err) => {
                        tracing::debug!(
                            client_id = packet.client_id,
                            codec = packet.codec,
                            error = %err,
                            "voice packet decode skipped"
                        );
                        continue;
                    }
                };

                if pcm_opt.is_none() && !end_of_speech {
                    continue;
                }

                let users = state.teamspeak.users();
                let speaker = users
                    .into_iter()
                    .find(|u| u.id == u64::from(packet.client_id));
                let speaker_uid = speaker.as_ref().map(|u| u.uid.clone());
                let speaker_name = speaker.as_ref().map(|u| u.name.clone());
                let speaker_roles = vec!["todos".to_owned()];

                let voice_svc = state.voice.clone();
                let client_id = packet.client_id;
                let uid_for_task = speaker_uid.clone();
                let name_for_task = speaker_name.clone();
                let outcomes = match tokio::task::spawn_blocking(move || {
                    let mut all = Vec::new();
                    if let Some(samples) = pcm_opt {
                        let frame = VoicePcmFrame {
                            speaker_id: client_id,
                            speaker_uid: uid_for_task.clone(),
                            speaker_name: name_for_task.clone(),
                            speaker_roles: speaker_roles.clone(),
                            sample_rate: VOICE_SAMPLE_RATE_HZ,
                            samples,
                        };
                        all.extend(voice_svc.process_pcm_frame(&frame)?);
                    }
                    if end_of_speech {
                        all.extend(voice_svc.flush_speaker_utterance(
                            client_id,
                            uid_for_task,
                            name_for_task,
                            speaker_roles,
                        )?);
                    }
                    Ok::<_, crate::shared::error::AppError>(all)
                })
                .await
                {
                    Ok(Ok(list)) => list,
                    Ok(Err(err)) => {
                        tracing::warn!(
                            client_id = packet.client_id,
                            error = %err,
                            "live voice recognition error"
                        );
                        continue;
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "live voice recognition task join error");
                        continue;
                    }
                };

                let mut recorded_history = false;
                let has_matched_in_batch = outcomes
                    .iter()
                    .any(|o| matches!(o, LiveVoiceOutcome::Matched(_)));
                for outcome in outcomes {
                    match outcome {
                        LiveVoiceOutcome::Buffering => {}
                        LiveVoiceOutcome::WakeWordDetected { confidence } => {
                            // If wake word + command arrived in the same utterance, proceed
                            // directly to the command's own pre-action confirmation instead of
                            // asking "Como posso ajudar?" first.
                            if !has_matched_in_batch {
                                tracing::info!(
                                    client_id = packet.client_id,
                                    confidence,
                                    "voice wake word detected; speaking prompt in TeamSpeak"
                                );
                                if let Err(err) = speak_tts_and_clear_vad(
                                    &state,
                                    &settings,
                                    WAKE_WORD_PROMPT_TEXT,
                                )
                                .await
                                {
                                    tracing::warn!(
                                        client_id = packet.client_id,
                                        error = %err,
                                        "wake word TTS prompt failed"
                                    );
                                }
                                // Drain any stale packets queued while the bot was speaking
                                // "Como posso ajudar?", clear VAD buffers, and THEN start the
                                // full wake-word timeout window so the user gets every second
                                // configured (e.g. 10s) to speak their command.
                                while voice_rx.try_recv().is_ok() {}
                                state.voice.clear_vad_buffers();
                                state.voice.renew_wake_word_window(
                                    packet.client_id,
                                    settings.wake_word_timeout_seconds,
                                );
                            }
                        }
                        LiveVoiceOutcome::SpeakFallback { text } => {
                            tracing::info!(
                                client_id = packet.client_id,
                                "voice fallback response; speaking in TeamSpeak"
                            );
                            if let Err(err) =
                                speak_tts_and_clear_vad(&state, &settings, &text).await
                            {
                                tracing::warn!(
                                    client_id = packet.client_id,
                                    error = %err,
                                    "fallback TTS prompt failed"
                                );
                            }
                            while voice_rx.try_recv().is_ok() {}
                            state.voice.clear_vad_buffers();
                        }
                        LiveVoiceOutcome::Rejected(TriggerRejection::EmptyUtterance) => {
                            tracing::debug!(
                                client_id = packet.client_id,
                                "empty voice utterance ignored (not persisted)"
                            );
                        }
                        LiveVoiceOutcome::Rejected(reason) => {
                            recorded_history = true;
                            tracing::info!(
                                client_id = packet.client_id,
                                reason = reason.short_reason(),
                                "voice utterance did not trigger an action"
                            );
                        }
                        LiveVoiceOutcome::Matched(matched) => {
                            recorded_history = true;
                            let _dispatch_guard = command_dispatch_lock().lock().await;
                            let started = Instant::now();
                            let requested_by = speaker_uid
                                .clone()
                                .unwrap_or_else(|| format!("ts:{}", packet.client_id));
                            tracing::info!(
                                client_id = packet.client_id,
                                trigger = %matched.trigger.name,
                                action = %matched.trigger.action,
                                confidence = matched.confidence,
                                "voice trigger matched; preparing action and pre-action TTS confirmation"
                            );

                            let prepared = match ActionDispatcher::prepare(
                                &state,
                                &matched.trigger.action,
                                &matched.parameters,
                                &settings,
                                &requested_by,
                                speaker_name.clone(),
                            )
                            .await
                            {
                                Ok(p) => p,
                                Err(err) => {
                                    tracing::warn!(
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        error = %err,
                                        "voice trigger action preparation failed"
                                    );
                                    let _ =
                                        state.voice.repo().record_history(&NewVoiceHistoryEntry {
                                            trigger_id: Some(matched.trigger.id.clone()),
                                            trigger_name: matched.trigger.name.clone(),
                                            phrase_matched: matched.phrase_matched.clone(),
                                            spoken_text: Some(matched.spoken_text.clone()),
                                            action: Some(matched.trigger.action.clone()),
                                            status: VoiceHistoryStatus::Error,
                                            confidence: matched.confidence,
                                            latency_ms: i64::try_from(
                                                started.elapsed().as_millis(),
                                            )
                                            .unwrap_or(0),
                                            error: Some(err.to_string()),
                                        });
                                    if settings.tts_enabled {
                                        let err_msg =
                                            spoken_error_for_action(&matched.trigger.action, &err);
                                        let _ = speak_tts_and_clear_vad(&state, &settings, err_msg)
                                            .await;
                                    }
                                    continue;
                                }
                            };

                            let confirmation = if settings.tts_enabled {
                                prepared.render_confirmation(&matched.trigger.response_tts)
                            } else {
                                None
                            };
                            let history_phrase = prepared.history_phrase(&matched.phrase_matched);

                            let exec_result = run_confirmed_action(
                                confirmation.as_deref(),
                                |text| {
                                    let state = state.clone();
                                    let settings = settings.clone();
                                    let text = text.to_owned();
                                    async move {
                                        speak_tts_and_clear_vad(&state, &settings, &text).await
                                    }
                                },
                                || ActionDispatcher::execute(&state, &prepared, &settings),
                            )
                            .await;

                            let latency_ms =
                                i64::try_from(started.elapsed().as_millis()).unwrap_or(0);
                            match exec_result {
                                Ok(detail) => {
                                    tracing::info!(
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        detail = %detail,
                                        "voice trigger action executed"
                                    );
                                    let _ =
                                        state.voice.repo().record_history(&NewVoiceHistoryEntry {
                                            trigger_id: Some(matched.trigger.id.clone()),
                                            trigger_name: matched.trigger.name.clone(),
                                            phrase_matched: history_phrase,
                                            spoken_text: Some(matched.spoken_text.clone()),
                                            action: Some(matched.trigger.action.clone()),
                                            status: VoiceHistoryStatus::Completed,
                                            confidence: matched.confidence,
                                            latency_ms,
                                            error: None,
                                        });
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        error = %err,
                                        "voice trigger action execution failed"
                                    );
                                    let _ =
                                        state.voice.repo().record_history(&NewVoiceHistoryEntry {
                                            trigger_id: Some(matched.trigger.id.clone()),
                                            trigger_name: matched.trigger.name.clone(),
                                            phrase_matched: history_phrase,
                                            spoken_text: Some(matched.spoken_text.clone()),
                                            action: Some(matched.trigger.action.clone()),
                                            status: VoiceHistoryStatus::Error,
                                            confidence: matched.confidence,
                                            latency_ms,
                                            error: Some(err.to_string()),
                                        });
                                    if settings.tts_enabled {
                                        let err_msg =
                                            spoken_error_for_action(&matched.trigger.action, &err);
                                        let _ = speak_tts_and_clear_vad(&state, &settings, err_msg)
                                            .await;
                                    }
                                }
                            }
                        }
                    }
                }
                if recorded_history {
                    state.broadcast("voice_triggers.executed", serde_json::json!({}));
                    state.broadcast("history.updated", serde_json::json!({}));
                }
            }
        });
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
        Self {
            repo: VoiceTriggersRepository::new(db),
            recognizer,
            whisper,
            tts,
            decoder,
            runtime: Arc::new(Mutex::new(VoiceRuntime {
                vad_by_speaker: HashMap::new(),
                wake_word: WakeWordState::new(),
                engine: TriggerEngine::new(),
            })),
        }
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
            Err(primary_err) if settings.tts_provider.eq_ignore_ascii_case("piper") => {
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
                .and_then(WebRtcVadSegmenter::flush)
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
        let wake_check = if !wake_already_active && !settings.wake_word.trim().is_empty() {
            let mut rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Some(rt.wake_word.detect_in_pcm(
                self.recognizer.as_ref(),
                frame.speaker_id,
                pcm,
                &settings.wake_word,
                settings.wake_word_sensitivity,
                settings.wake_word_timeout_seconds,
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
                    initial_prompt: Some(format!(
                        "{}, tocar música, pausar, pular, volume, vídeo",
                        settings.wake_word
                    )),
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
