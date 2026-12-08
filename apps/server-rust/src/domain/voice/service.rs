use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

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
    NewVoiceHistoryEntry, VoiceActionParameters, VoiceHistoryStatus, VoiceRecognitionMode,
    VoiceSettings, VoiceTriggersRepository,
};
use crate::shared::error::AppResult;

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

                let pcm_samples = match decoder.ingest_packet(&packet).await {
                    Ok(Some(samples)) => samples,
                    Ok(None) => continue,
                    Err(err) => {
                        tracing::debug!(
                            client_id = packet.client_id,
                            error = %err,
                            "voice packet decode skipped"
                        );
                        continue;
                    }
                };

                let users = state.teamspeak.users();
                let speaker = users
                    .into_iter()
                    .find(|u| u.id == u64::from(packet.client_id));
                let frame = VoicePcmFrame {
                    speaker_id: packet.client_id,
                    speaker_uid: speaker.as_ref().map(|u| u.uid.clone()),
                    speaker_name: speaker.as_ref().map(|u| u.name.clone()),
                    speaker_roles: vec!["todos".to_owned()],
                    sample_rate: VOICE_SAMPLE_RATE_HZ,
                    samples: pcm_samples,
                };

                let voice_svc = state.voice.clone();
                let outcomes =
                    match tokio::task::spawn_blocking(move || voice_svc.process_pcm_frame(&frame))
                        .await
                    {
                        Ok(Ok(list)) => list,
                        Ok(Err(err)) => {
                            tracing::debug!(error = %err, "live voice recognition error");
                            continue;
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "live voice recognition task join error");
                            continue;
                        }
                    };

                for outcome in outcomes {
                    if let LiveVoiceOutcome::Matched(matched) = outcome {
                        let requested_by = speaker
                            .as_ref()
                            .map_or_else(|| format!("ts:{}", packet.client_id), |u| u.uid.clone());
                        let requested_name = speaker.as_ref().map(|u| u.name.clone());
                        if let Err(err) = ActionDispatcher::dispatch(
                            &state,
                            &matched.trigger.action,
                            &matched.parameters,
                            &settings,
                            &requested_by,
                            requested_name,
                        )
                        .await
                        {
                            tracing::warn!(
                                trigger = %matched.trigger.name,
                                action = %matched.trigger.action,
                                error = %err,
                                "voice trigger action dispatch failed"
                            );
                        }
                        state.broadcast("voice_triggers.executed", serde_json::json!({}));
                    }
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
            let outcome = self.process_utterance(&settings, &triggers, frame, &pcm)?;
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    fn process_utterance(
        &self,
        settings: &VoiceSettings,
        triggers: &[crate::infrastructure::repositories::voice_triggers::VoiceTrigger],
        frame: &VoicePcmFrame,
        pcm: &[i16],
    ) -> AppResult<LiveVoiceOutcome> {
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

        // Step 2: Run full command recognition in restricted (default) or free (optional) mode.
        let hyp = match settings.recognition_mode {
            VoiceRecognitionMode::Restricted => {
                let grammar = build_restricted_grammar(&settings.wake_word, triggers);
                self.recognizer.recognize_restricted(pcm, &grammar)?
            }
            VoiceRecognitionMode::Free => self.recognizer.recognize_free(pcm)?,
        };

        // If the speaker only said the wake word, keep the window open for the follow-up command.
        if let Some(ref wake) = wake_check
            && wake.detected
        {
            let (_, after_wake) = crate::domain::voice::wake_word::strip_wake_word_prefix(
                &hyp.text,
                &settings.wake_word,
            );
            if after_wake.is_empty() {
                return Ok(LiveVoiceOutcome::WakeWordDetected {
                    confidence: wake.confidence,
                });
            }
        }

        let ctx = TriggerEvaluationContext {
            raw_text: hyp.text,
            confidence: hyp.confidence,
            wake_word_active: wake_already_active
                || wake_check.as_ref().is_some_and(|w| w.detected),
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
                Ok(LiveVoiceOutcome::Matched(Box::new(matched)))
            }
            Err(rejection) => {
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
                Ok(LiveVoiceOutcome::Rejected(rejection))
            }
        }
    }
}
