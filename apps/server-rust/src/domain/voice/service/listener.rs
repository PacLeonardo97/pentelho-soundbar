//! `TeamSpeak` voice ingress and confirmed action orchestration.
use super::{
    ActionDispatcher, AppState, Instant, LiveVoiceOutcome, NewVoiceHistoryEntry,
    RawTeamspeakVoicePacket, StreamforgeVoiceAudioDecoder, TriggerRejection, VOICE_SAMPLE_RATE_HZ,
    VoiceHistoryStatus, VoicePcmFrame, VoiceTriggerService, WAKE_WORD_PROMPT_TEXT,
    command_dispatch_lock, is_bot_speaking, run_confirmed_action, speak_tts_and_clear_vad,
    spoken_error_for_action,
};

impl VoiceTriggerService {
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
}
