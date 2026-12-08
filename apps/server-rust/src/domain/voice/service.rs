use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::actions::ActionDispatcher;
use crate::domain::voice::ports::{
    LocalTtsSynthesizer, RawTeamspeakVoicePacket, SpeechRecognizer, TtsSynthesisRequest,
    TtsSynthesisResult, VOICE_SAMPLE_RATE_HZ, VoiceAudioDecoder, VoicePcmFrame, VoiceProvider,
};
use crate::domain::voice::streamforge_adapter::StreamforgeVoiceAudioDecoder;
use crate::domain::voice::trigger_engine::{
    TriggerEngine, TriggerEvaluationContext, TriggerMatch, TriggerRejection,
};
use crate::domain::voice::tts::LocalTtsService;
use crate::domain::voice::vad::WebRtcVadSegmenter;
use crate::domain::voice::vosk::{VoskRecognizer, build_restricted_grammar};
use crate::domain::voice::wake_word::WakeWordState;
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

/// Central orchestrator for offline Voice Triggers (WebRTC VAD + Vosk + Wake Word +
/// Trigger Engine + Local TTS + SQLite persistence).
#[derive(Clone)]
pub struct VoiceTriggerService {
    repo: VoiceTriggersRepository,
    recognizer: Arc<dyn SpeechRecognizer>,
    tts: Arc<dyn LocalTtsSynthesizer>,
    decoder: Arc<dyn VoiceAudioDecoder>,
    runtime: Arc<Mutex<VoiceRuntime>>,
}

impl VoiceTriggerService {
    #[must_use]
    pub fn new(db: Database, data_root: &Path) -> Self {
        Self::with_adapters(
            db,
            Arc::new(VoskRecognizer::from_env(data_root)),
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
                            tracing::info!(
                                client_id = packet.client_id,
                                confidence,
                                "voice wake word detected; speaking prompt in TeamSpeak"
                            );
                            let voice_for_tts = state.voice.clone();
                            let settings_for_tts = settings.clone();
                            let synth = tokio::task::spawn_blocking(move || {
                                voice_for_tts.synthesize_tts_with_fallback(
                                    WAKE_WORD_PROMPT_TEXT,
                                    &settings_for_tts,
                                )
                            })
                            .await;
                            match synth {
                                Ok(Ok(tts_res)) => {
                                    let wav_path = tts_res.wav_path;
                                    if let Err(err) = crate::domain::voice::streamforge_adapter::play_tts_wav_to_teamspeak(
                                        &state,
                                        &wav_path,
                                        settings.tts_volume,
                                    )
                                    .await
                                    {
                                        tracing::warn!(
                                            client_id = packet.client_id,
                                            error = %err,
                                            "failed to play wake word TTS prompt in TeamSpeak"
                                        );
                                    }
                                    let _ = std::fs::remove_file(&wav_path);
                                }
                                Ok(Err(err)) => {
                                    tracing::warn!(
                                        client_id = packet.client_id,
                                        error = %err,
                                        "local TTS unavailable for wake word prompt"
                                    );
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        error = %err,
                                        "wake word TTS synthesis task join error"
                                    );
                                }
                            }
                            // Renew the wake-word window after speaking so the user has the full
                            // timeout to say their command.
                            if !has_matched_in_batch {
                                state.voice.renew_wake_word_window(
                                    packet.client_id,
                                    settings.wake_word_timeout_seconds,
                                );
                            }
                        }
                        LiveVoiceOutcome::SpeakFallback { text } => {
                            tracing::info!(
                                client_id = packet.client_id,
                                "voice command unrecognized after wake word; speaking fallback prompt in TeamSpeak"
                            );
                            let voice_for_tts = state.voice.clone();
                            let settings_for_tts = settings.clone();
                            let synth = tokio::task::spawn_blocking(move || {
                                voice_for_tts.synthesize_tts_with_fallback(&text, &settings_for_tts)
                            })
                            .await;
                            match synth {
                                Ok(Ok(tts_res)) => {
                                    let wav_path = tts_res.wav_path;
                                    if let Err(err) = crate::domain::voice::streamforge_adapter::play_tts_wav_to_teamspeak(
                                        &state,
                                        &wav_path,
                                        settings.tts_volume,
                                    )
                                    .await
                                    {
                                        tracing::warn!(
                                            client_id = packet.client_id,
                                            error = %err,
                                            "failed to play unrecognized fallback TTS in TeamSpeak"
                                        );
                                    }
                                    let _ = std::fs::remove_file(&wav_path);
                                }
                                Ok(Err(err)) => {
                                    tracing::warn!(
                                        client_id = packet.client_id,
                                        error = %err,
                                        "local TTS unavailable for unrecognized fallback prompt"
                                    );
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        error = %err,
                                        "unrecognized fallback TTS task join error"
                                    );
                                }
                            }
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
                            let requested_by = speaker_uid
                                .clone()
                                .unwrap_or_else(|| format!("ts:{}", packet.client_id));
                            tracing::info!(
                                client_id = packet.client_id,
                                trigger = %matched.trigger.name,
                                action = %matched.trigger.action,
                                confidence = matched.confidence,
                                "voice trigger matched; dispatching action"
                            );
                            match ActionDispatcher::dispatch(
                                &state,
                                &matched.trigger.action,
                                &matched.parameters,
                                &settings,
                                &requested_by,
                                speaker_name.clone(),
                            )
                            .await
                            {
                                Ok(detail) => {
                                    tracing::info!(
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        detail = %detail,
                                        "voice trigger action executed"
                                    );
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        error = %err,
                                        "voice trigger action dispatch failed"
                                    );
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
        Self {
            repo: VoiceTriggersRepository::new(db),
            recognizer,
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

    pub fn providers(&self) -> Vec<VoiceProvider> {
        let mut list = vec![self.recognizer.probe()];
        list.extend(self.tts.probe_providers());
        list
    }

    /// Reports the honest operational status of Voice Triggers.
    /// Never claims `listening` when disabled, when Vosk/model is missing, or when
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

        let stt_probe = self.recognizer.probe();
        if !stt_probe.available {
            return Ok(VoiceRecognitionStatus {
                state: "unavailable".to_owned(),
                detail: stt_probe.error.unwrap_or_else(|| {
                    "Reconhecedor Vosk offline indisponível no ambiente atual.".to_owned()
                }),
                last_recognized_at,
            });
        }

        if !self.decoder.is_available() {
            return Ok(VoiceRecognitionStatus {
                state: "degraded".to_owned(),
                detail: self.decoder.unavailable_reason().unwrap_or_else(|| {
                    "Vosk pronto; captura de áudio ao vivo do TeamSpeak aguardando adapter Opus->PCM."
                        .to_owned()
                }),
                last_recognized_at,
            });
        }

        if !ts_connected {
            return Ok(VoiceRecognitionStatus {
                state: "degraded".to_owned(),
                detail: "Vosk pronto, mas o bot está desconectado do TeamSpeak.".to_owned(),
                last_recognized_at,
            });
        }

        let mode_label = match settings.recognition_mode {
            VoiceRecognitionMode::Restricted => "gramática restrita",
            VoiceRecognitionMode::Free => "reconhecimento livre",
        };
        Ok(VoiceRecognitionStatus {
            state: "listening".to_owned(),
            detail: format!(
                "Reconhecimento offline ativo com Vosk ({}, {mode_label}).",
                settings.stt_model
            ),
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
        let wake_already_active = {
            let rt = self
                .runtime
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            rt.wake_word.is_active(frame.speaker_id)
        };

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
        let has_enabled_pattern_trigger = triggers
            .iter()
            .any(|t| t.enabled && t.match_type == VoiceMatchType::Pattern);

        // Step 2: Run full command recognition in restricted (default) or free (optional) mode.
        let mut hyp = match settings.recognition_mode {
            VoiceRecognitionMode::Restricted => {
                let grammar = build_restricted_grammar(&settings.wake_word, triggers);
                self.recognizer.recognize_restricted(pcm, &grammar)?
            }
            VoiceRecognitionMode::Free => self.recognizer.recognize_free(pcm)?,
        };

        // When restricted grammar encounters out-of-vocabulary tokens (e.g. open-ended `{query}`
        // like "Daft Punk") after a confirmed wake word and a pattern trigger is enabled,
        // run a targeted offline Vosk free-recognition pass on this utterance.
        if settings.recognition_mode == VoiceRecognitionMode::Restricted
            && wake_active
            && has_enabled_pattern_trigger
            && hyp.text.contains("[unk]")
            && let Ok(free_hyp) = self.recognizer.recognize_free(pcm)
            && !free_hyp.text.trim().is_empty()
        {
            hyp = free_hyp;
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
            raw_text: hyp.text,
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
                self.repo.record_history(&NewVoiceHistoryEntry {
                    trigger_id: Some(matched.trigger.id.clone()),
                    trigger_name: matched.trigger.name.clone(),
                    phrase_matched: matched.phrase_matched.clone(),
                    action: Some(matched.trigger.action.clone()),
                    status: VoiceHistoryStatus::Completed,
                    confidence: matched.confidence,
                    latency_ms: hyp.latency_ms,
                    error: None,
                })?;
                let mut outcomes = Vec::with_capacity(2);
                // When wake word + command arrived together, speak "Como posso ajudar?" first,
                // then dispatch the matched action.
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
                // Do not flood voice_trigger_history / history_entries with empty noise frames.
                Ok(vec![LiveVoiceOutcome::Rejected(
                    TriggerRejection::EmptyUtterance,
                )])
            }
            Err(rejection) => {
                let should_speak_fallback = wake_active
                    && matches!(
                        rejection,
                        TriggerRejection::NoMatch | TriggerRejection::LowConfidence { .. }
                    )
                    && !settings.unrecognized_response_tts.trim().is_empty();
                if should_speak_fallback {
                    let mut rt = self
                        .runtime
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    rt.wake_word.consume(frame.speaker_id);
                }

                self.repo.record_history(&NewVoiceHistoryEntry {
                    trigger_id: None,
                    trigger_name: "Ignorado".to_owned(),
                    phrase_matched: rejection.short_reason().to_owned(),
                    action: None,
                    status: VoiceHistoryStatus::Ignored,
                    confidence: hyp.confidence,
                    latency_ms: hyp.latency_ms,
                    error: None,
                })?;

                let mut outcomes = vec![LiveVoiceOutcome::Rejected(rejection)];
                if should_speak_fallback {
                    outcomes.push(LiveVoiceOutcome::SpeakFallback {
                        text: settings.unrecognized_response_tts.trim().to_owned(),
                    });
                }
                Ok(outcomes)
            }
        }
    }
}
