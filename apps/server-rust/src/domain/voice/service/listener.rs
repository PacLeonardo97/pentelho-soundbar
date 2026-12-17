//! `TeamSpeak` voice ingress and confirmed action orchestration.
//!
//! Architecture: two decoupled, bounded stages so slow STT (Vosk/Whisper), TTS playback,
//! SQLite writes, or YouTube/yt-dlp preparation NEVER stall the `TeamSpeak` `PT_VOICE`
//! receive queue (`voice_rx`):
//!
//! 1. **Fast Ingress & VAD Task**: drains `voice_rx` (128 packets), decodes Opus -> 16 kHz
//!    PCM via `StreamforgeVoiceAudioDecoder`, runs Earshot 2.x neural VAD, and enqueues
//!    completed speech utterances into a bounded utterance channel (capacity 16).
//! 2. **Recognition & Action Worker**: consumes completed utterances, runs Vosk/Whisper in
//!    `spawn_blocking`, evaluates triggers, plays pre-action TTS, and dispatches actions
//!    with end-to-end `correlation_id` tracing.

use std::time::Duration;

use uuid::Uuid;

use super::{
    ActionDispatcher, AppState, AudioSource, Instant, LiveVoiceOutcome, NewVoiceHistoryEntry,
    RawTeamspeakVoicePacket, SessionCloseReason, TriggerRejection, VoiceHistoryStatus,
    VoiceTriggerService, WAKE_WORD_PROMPT_TEXT, command_dispatch_lock, is_bot_speaking,
    run_confirmed_action, speak_tts_and_clear_vad, spoken_error_for_action,
};
use crate::infrastructure::observability::spawn_supervised_task;

const VOICE_PACKET_QUEUE_CAPACITY: usize = 128;
const UTTERANCE_QUEUE_CAPACITY: usize = 16;
const SETTINGS_CACHE_TTL: Duration = Duration::from_secs(1);

struct CompletedUtterance {
    correlation_id: Uuid,
    enqueued_at: Instant,
    captured_at: Instant,
    speaker_id: u16,
    speaker_uid: Option<String>,
    speaker_name: Option<String>,
    speaker_roles: Vec<String>,
    pcm: Vec<i16>,
}

impl VoiceTriggerService {
    /// Spawns the decoupled live `TeamSpeak` `PT_VOICE` -> `StreamForge` Opus->PCM16k ->
    /// Earshot 2.x VAD -> bounded utterance queue -> Wake Word -> Vosk/Whisper ->
    /// `TriggerEngine` -> `ActionDispatcher` pipeline.
    #[allow(clippy::too_many_lines)]
    pub fn spawn_teamspeak_voice_listener(state: AppState) {
        let (voice_tx, mut voice_rx) =
            tokio::sync::mpsc::channel::<RawTeamspeakVoicePacket>(VOICE_PACKET_QUEUE_CAPACITY);
        state.teamspeak.set_voice_sender(voice_tx);

        let (utterance_tx, mut utterance_rx) =
            tokio::sync::mpsc::channel::<CompletedUtterance>(UTTERANCE_QUEUE_CAPACITY);

        let ingress_state = state.clone();
        spawn_supervised_task("voice_ingress_vad", async move {
            let decoder = ingress_state.voice.decoder.clone();
            let mut batch_started = std::collections::HashMap::new();
            let mut decoder_cutoff = decoder.reset_cutoff();
            let mut cached_enabled = false;
            let mut last_settings_refresh = Instant::now()
                .checked_sub(Duration::from_secs(60))
                .unwrap_or_else(Instant::now);
            let mut packets_received: u64 = 0;
            let mut decode_errors: u64 = 0;
            let mut utterances_dropped: u64 = 0;

            while let Some(packet) = voice_rx.recv().await {
                packets_received = packets_received.saturating_add(1);
                if is_bot_speaking() {
                    // Discard echo / feedback packets while the bot itself is speaking TTS.
                    continue;
                }

                if last_settings_refresh.elapsed() >= SETTINGS_CACHE_TTL {
                    match ingress_state.voice.repo().get_settings() {
                        Ok(s) => {
                            ingress_state.voice.apply_settings_live(&s);
                            cached_enabled = s.enabled;
                        }
                        Err(err) => {
                            tracing::warn!(
                                target: "soundbot::voice::ingress",
                                error = %err,
                                "failed to refresh voice settings in ingress task"
                            );
                        }
                    }
                    last_settings_refresh = Instant::now();
                }
                if !cached_enabled {
                    continue;
                }

                let reset_cutoff = decoder.reset_cutoff();
                if reset_cutoff != decoder_cutoff {
                    batch_started.clear();
                    decoder_cutoff = reset_cutoff;
                }
                if reset_cutoff.is_some_and(|cutoff| packet.received_at < cutoff) {
                    continue;
                }
                let end_of_speech = packet.opus_payload.is_empty();
                if batch_started.len() >= 32 {
                    batch_started.retain(|_, started: &mut Instant| {
                        started.elapsed() < Duration::from_secs(30)
                    });
                }
                if batch_started.len() < 32 || batch_started.contains_key(&packet.client_id) {
                    batch_started
                        .entry(packet.client_id)
                        .or_insert(packet.received_at);
                }
                let pcm_opt = match decoder.ingest_packet(&packet).await {
                    Ok(samples) => samples,
                    Err(err) => {
                        decode_errors = decode_errors.saturating_add(1);
                        if decode_errors == 1 || decode_errors.is_multiple_of(50) {
                            tracing::warn!(
                                target: "soundbot::voice::ingress",
                                client_id = packet.client_id,
                                codec = packet.codec,
                                decode_errors,
                                error = %err,
                                "voice packet decode skipped (rate-limited)"
                            );
                        }
                        continue;
                    }
                };

                if pcm_opt.is_none() && !end_of_speech {
                    continue;
                }

                let mut completed_segments = Vec::new();
                if let Some(samples) = pcm_opt {
                    let captured_at = batch_started
                        .remove(&packet.client_id)
                        .unwrap_or(packet.received_at);
                    completed_segments.extend(ingress_state.voice.segment_pcm_frames_at(
                        packet.client_id,
                        &samples,
                        captured_at,
                    ));
                }
                if end_of_speech
                    && let Some(flushed) = ingress_state.voice.flush_vad_frame(packet.client_id)
                {
                    completed_segments.push(flushed);
                }

                if end_of_speech {
                    batch_started.remove(&packet.client_id);
                }
                if completed_segments.is_empty() {
                    continue;
                }

                let users = ingress_state.teamspeak.users();
                let speaker = users
                    .into_iter()
                    .find(|u| u.id == u64::from(packet.client_id));
                let speaker_uid = speaker.as_ref().map(|u| u.uid.clone());
                let speaker_name = speaker.as_ref().map(|u| u.name.clone());

                for segment in completed_segments {
                    let captured_at = segment.captured_at;
                    let pcm = segment.samples_i16;
                    let correlation_id = Uuid::new_v4();
                    let duration_ms = (pcm.len() * 1000) / 16_000;
                    let queue_depth =
                        UTTERANCE_QUEUE_CAPACITY.saturating_sub(utterance_tx.capacity());
                    let item = CompletedUtterance {
                        correlation_id,
                        enqueued_at: Instant::now(),
                        captured_at,
                        speaker_id: packet.client_id,
                        speaker_uid: speaker_uid.clone(),
                        speaker_name: speaker_name.clone(),
                        speaker_roles: vec!["todos".to_owned()],
                        pcm,
                    };
                    match utterance_tx.try_send(item) {
                        Ok(()) => {
                            tracing::debug!(
                                target: "soundbot::voice::ingress",
                                %correlation_id,
                                client_id = packet.client_id,
                                duration_ms,
                                end_of_speech,
                                queue_depth,
                                queue_capacity = UTTERANCE_QUEUE_CAPACITY,
                                packets_received,
                                "VAD segmented speech utterance enqueued for STT"
                            );
                        }
                        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                            utterances_dropped = utterances_dropped.saturating_add(1);
                            tracing::warn!(
                                target: "soundbot::voice::ingress",
                                %correlation_id,
                                client_id = packet.client_id,
                                duration_ms,
                                utterances_dropped,
                                queue_capacity = UTTERANCE_QUEUE_CAPACITY,
                                "bounded voice utterance queue full; dropping utterance to preserve TeamSpeak ingress"
                            );
                        }
                        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                            tracing::error!(
                                target: "soundbot::voice::ingress",
                                "voice recognition worker channel closed unexpectedly"
                            );
                            return;
                        }
                    }
                }
            }
        });

        spawn_supervised_task("voice_recognition_worker", async move {
            loop {
                let next_deadline = state.voice.next_session_deadline();
                let utterance = match next_deadline {
                    Some(deadline) => {
                        tokio::select! {
                            maybe = utterance_rx.recv() => match maybe {
                                Some(u) => u,
                                None => break,
                            },
                            () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                                if !state.teamspeak.status().connected {
                                    let closed = state.voice.on_teamspeak_disconnected();
                                    if !closed.is_empty() {
                                        tracing::info!(
                                            target: "soundbot::voice::worker",
                                            cleared = closed.len(),
                                            "cleared TeamSpeak voice sessions after transport disconnect"
                                        );
                                    }
                                    continue;
                                }
                                let expired = match state.voice.expire_due_sessions() {
                                    Ok(list) => list,
                                    Err(err) => {
                                        tracing::warn!(
                                            target: "soundbot::voice::worker",
                                            error = %err,
                                            "failed to expire due voice sessions"
                                        );
                                        continue;
                                    }
                                };
                                let settings = state.voice.repo().get_settings().ok();
                                for item in expired {
                                    tracing::info!(
                                        target: "soundbot::voice::worker",
                                        session_id = %item.session.session_id,
                                        correlation_id = %item.session.correlation_id,
                                        "voice command window timed out; emitting single fallback"
                                    );
                                    if let (Some(text), Some(settings)) =
                                        (item.fallback_text.as_deref(), settings.as_ref())
                                        && let Err(err) =
                                            speak_tts_and_clear_vad(&state, settings, text).await
                                    {
                                        tracing::warn!(
                                            target: "soundbot::voice::worker",
                                            session_id = %item.session.session_id,
                                            error = %err,
                                            "timeout fallback TTS prompt failed"
                                        );
                                    }
                                    while utterance_rx.try_recv().is_ok() {}
                                    state.voice.clear_vad_buffers();
                                    let client_id = match item.session.source {
                                        AudioSource::TeamSpeak { client_id, .. } => Some(client_id),
                                        _ => None,
                                    };
                                    state.broadcast(
                                        "voice_engine.session.updated",
                                        serde_json::json!({
                                            "clientId": client_id,
                                            "sessionId": item.session.session_id,
                                            "state": "idle",
                                            "reason": "timeout",
                                        }),
                                    );
                                    state.broadcast("history.updated", serde_json::json!({}));
                                }
                                continue;
                            }
                        }
                    }
                    None => match utterance_rx.recv().await {
                        Some(u) => u,
                        None => break,
                    },
                };
                let correlation_id = utterance.correlation_id;
                let queue_wait_ms =
                    u64::try_from(utterance.enqueued_at.elapsed().as_millis()).unwrap_or(0);
                let utterance_ms = (utterance.pcm.len() * 1000) / 16_000;

                if is_bot_speaking() {
                    tracing::debug!(
                        target: "soundbot::voice::worker",
                        %correlation_id,
                        client_id = utterance.speaker_id,
                        "discarding queued utterance while bot is speaking TTS"
                    );
                    continue;
                }

                let settings = match state.voice.repo().get_settings() {
                    Ok(s) => s,
                    Err(err) => {
                        tracing::warn!(
                            target: "soundbot::voice::worker",
                            %correlation_id,
                            error = %err,
                            "failed to load voice settings in recognition worker"
                        );
                        continue;
                    }
                };
                if !settings.enabled {
                    continue;
                }

                let voice_svc = state.voice.clone();
                let client_id = utterance.speaker_id;
                let speaker_uid = utterance.speaker_uid.clone();
                let speaker_name = utterance.speaker_name.clone();
                let uid_for_task = speaker_uid.clone();
                let name_for_task = speaker_name.clone();
                let roles_for_task = utterance.speaker_roles;
                let pcm = utterance.pcm;

                let captured_at = utterance.captured_at;
                let process_started = Instant::now();
                let outcomes = match tokio::task::spawn_blocking(move || {
                    voice_svc.evaluate_segmented_utterance_at(
                        client_id,
                        uid_for_task,
                        name_for_task,
                        roles_for_task,
                        &pcm,
                        captured_at,
                    )
                })
                .await
                {
                    Ok(Ok(list)) => list,
                    Ok(Err(err)) => {
                        tracing::warn!(
                            target: "soundbot::voice::worker",
                            %correlation_id,
                            client_id,
                            stt_provider = %settings.stt_provider,
                            queue_wait_ms,
                            utterance_ms,
                            elapsed_ms = u64::try_from(process_started.elapsed().as_millis()).unwrap_or(0),
                            error = %err,
                            "live voice recognition error"
                        );
                        continue;
                    }
                    Err(err) => {
                        tracing::error!(
                            target: "soundbot::voice::worker",
                            %correlation_id,
                            client_id,
                            is_panic = err.is_panic(),
                            error = %err,
                            "live voice recognition blocking task join error"
                        );
                        continue;
                    }
                };

                let stt_elapsed_ms =
                    u64::try_from(process_started.elapsed().as_millis()).unwrap_or(0);
                let mut recorded_history = false;
                let has_matched_in_batch = outcomes
                    .iter()
                    .any(|o| matches!(o, LiveVoiceOutcome::Matched(_)));

                for outcome in outcomes {
                    match outcome {
                        LiveVoiceOutcome::Buffering => {}
                        LiveVoiceOutcome::WakeWordDetected {
                            confidence,
                            session_id,
                        } => {
                            if !has_matched_in_batch {
                                let source = AudioSource::TeamSpeak {
                                    client_id,
                                    user_uid: speaker_uid.clone(),
                                    channel_id: None,
                                };
                                tracing::info!(
                                    target: "soundbot::voice::worker",
                                    %correlation_id,
                                    %session_id,
                                    client_id,
                                    confidence,
                                    queue_wait_ms,
                                    stt_elapsed_ms,
                                    "voice wake word detected; speaking prompt in TeamSpeak"
                                );
                                match speak_tts_and_clear_vad(
                                    &state,
                                    &settings,
                                    WAKE_WORD_PROMPT_TEXT,
                                )
                                .await
                                {
                                    Ok(()) => {
                                        // Drain any stale utterances queued while the bot was
                                        // speaking "Como posso ajudar?", clear VAD buffers, and
                                        // open ListeningCommand strictly AFTER playback completes.
                                        while utterance_rx.try_recv().is_ok() {}
                                        state.voice.clear_vad_buffers();
                                        if state.voice.on_acknowledgement_finished_for_source(
                                            &source,
                                            Some(session_id),
                                            settings.wake_word_timeout_seconds,
                                        ) {
                                            state.broadcast(
                                                "voice_engine.session.updated",
                                                serde_json::json!({
                                                    "clientId": client_id,
                                                    "sessionId": session_id,
                                                    "state": "listening_command",
                                                }),
                                            );
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!(
                                            target: "soundbot::voice::worker",
                                            %correlation_id,
                                            %session_id,
                                            client_id,
                                            error = %err,
                                            "wake word TTS prompt failed; cancelling acknowledging session without orphan timer"
                                        );
                                        state.voice.cancel_acknowledgement(
                                            &source,
                                            Some(session_id),
                                            SessionCloseReason::Error(err.to_string()),
                                        );
                                        while utterance_rx.try_recv().is_ok() {}
                                        state.voice.clear_vad_buffers();
                                        state.broadcast(
                                            "voice_engine.session.updated",
                                            serde_json::json!({
                                                "clientId": client_id,
                                                "sessionId": session_id,
                                                "state": "idle",
                                                "reason": "error",
                                            }),
                                        );
                                    }
                                }
                            }
                        }
                        LiveVoiceOutcome::SpeakFallback { text } => {
                            tracing::info!(
                                target: "soundbot::voice::worker",
                                %correlation_id,
                                client_id,
                                "voice fallback response; speaking in TeamSpeak"
                            );
                            if let Err(err) =
                                speak_tts_and_clear_vad(&state, &settings, &text).await
                            {
                                tracing::warn!(
                                    target: "soundbot::voice::worker",
                                    %correlation_id,
                                    client_id,
                                    error = %err,
                                    "fallback TTS prompt failed"
                                );
                            }
                            while utterance_rx.try_recv().is_ok() {}
                            state.voice.clear_vad_buffers();
                        }
                        LiveVoiceOutcome::Rejected(TriggerRejection::EmptyUtterance) => {
                            tracing::debug!(
                                target: "soundbot::voice::worker",
                                %correlation_id,
                                client_id,
                                "empty voice utterance ignored (not persisted)"
                            );
                        }
                        LiveVoiceOutcome::Rejected(reason) => {
                            recorded_history = true;
                            tracing::info!(
                                target: "soundbot::voice::worker",
                                %correlation_id,
                                client_id,
                                reason = reason.short_reason(),
                                queue_wait_ms,
                                stt_elapsed_ms,
                                "voice utterance did not trigger an action"
                            );
                        }
                        LiveVoiceOutcome::Matched(matched) => {
                            recorded_history = true;
                            let _dispatch_guard = command_dispatch_lock().lock().await;
                            let started = Instant::now();
                            let requested_by = speaker_uid
                                .clone()
                                .unwrap_or_else(|| format!("ts:{client_id}"));
                            tracing::info!(
                                target: "soundbot::voice::worker",
                                %correlation_id,
                                client_id,
                                trigger = %matched.trigger.name,
                                action = %matched.trigger.action,
                                confidence = matched.confidence,
                                queue_wait_ms,
                                stt_elapsed_ms,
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
                                        target: "soundbot::voice::worker",
                                        %correlation_id,
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        error = %err,
                                        "voice trigger action preparation failed"
                                    );
                                    if let Err(hist_err) =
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
                                        })
                                    {
                                        tracing::warn!(
                                            target: "soundbot::voice::worker",
                                            %correlation_id,
                                            error = %hist_err,
                                            "failed to record voice error history"
                                        );
                                    }
                                    if settings.tts_enabled {
                                        let err_msg =
                                            spoken_error_for_action(&matched.trigger.action, &err);
                                        if let Err(tts_err) =
                                            speak_tts_and_clear_vad(&state, &settings, err_msg)
                                                .await
                                        {
                                            tracing::warn!(
                                                target: "soundbot::voice::worker",
                                                %correlation_id,
                                                error = %tts_err,
                                                "failed to speak action preparation error TTS"
                                            );
                                        }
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
                                        target: "soundbot::voice::worker",
                                        %correlation_id,
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        detail = %detail,
                                        latency_ms,
                                        "voice trigger action executed"
                                    );
                                    if let Err(hist_err) =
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
                                        })
                                    {
                                        tracing::warn!(
                                            target: "soundbot::voice::worker",
                                            %correlation_id,
                                            error = %hist_err,
                                            "failed to record voice completion history"
                                        );
                                    }
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        target: "soundbot::voice::worker",
                                        %correlation_id,
                                        trigger = %matched.trigger.name,
                                        action = %matched.trigger.action,
                                        latency_ms,
                                        error = %err,
                                        "voice trigger action execution failed"
                                    );
                                    if let Err(hist_err) =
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
                                        })
                                    {
                                        tracing::warn!(
                                            target: "soundbot::voice::worker",
                                            %correlation_id,
                                            error = %hist_err,
                                            "failed to record voice execution error history"
                                        );
                                    }
                                    if settings.tts_enabled {
                                        let err_msg =
                                            spoken_error_for_action(&matched.trigger.action, &err);
                                        if let Err(tts_err) =
                                            speak_tts_and_clear_vad(&state, &settings, err_msg)
                                                .await
                                        {
                                            tracing::warn!(
                                                target: "soundbot::voice::worker",
                                                %correlation_id,
                                                error = %tts_err,
                                                "failed to speak action execution error TTS"
                                            );
                                        }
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
