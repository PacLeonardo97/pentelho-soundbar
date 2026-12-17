use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use soundbot_server::domain::voice::configuration::{
    DEFAULT_WAKE_WORD_TIMEOUT_SECONDS, MAX_WAKE_WORD_TIMEOUT_SECONDS,
    MIN_WAKE_WORD_TIMEOUT_SECONDS, clamp_wake_word_timeout,
};
use soundbot_server::domain::voice::engine::{
    ActivationPolicy, AudioFrame, AudioSource, KwsDetection, ProviderCapabilities,
    ProviderCategory, ProviderHealth, ProviderLifecycleState, SessionCloseReason,
    SessionTransitionError, SttProvider, TranscriptionRequest, TranscriptionResult, VoiceClock,
    VoiceError, VoiceSessionOrchestrator, VoiceSessionState, WakeWordDetector,
};
use soundbot_server::domain::voice::service::{LiveVoiceOutcome, VoiceTriggerService};
use soundbot_server::domain::voice::trigger_engine::TriggerRejection;
use soundbot_server::infrastructure::db::Database;
use uuid::Uuid;

use super::{MockReadyDecoder, MockTts, MockVoskRecognizer};

/// Deterministic monotonic clock for controlled-time tests (zero real sleeps).
struct ManualVoiceClock {
    now: Mutex<Instant>,
}

impl ManualVoiceClock {
    fn new(start: Instant) -> Self {
        Self {
            now: Mutex::new(start),
        }
    }

    fn advance(&self, delta: Duration) -> Instant {
        let mut guard = self.now.lock().expect("clock lock");
        *guard += delta;
        *guard
    }

    fn get(&self) -> Instant {
        *self.now.lock().expect("clock lock")
    }
}

impl VoiceClock for ManualVoiceClock {
    fn now(&self) -> Instant {
        self.get()
    }
}

/// Scripted KWS provider returning queued detections deterministically.
struct ScriptedKws {
    detections: Mutex<VecDeque<bool>>,
}

impl ScriptedKws {
    fn new(results: impl IntoIterator<Item = bool>) -> Self {
        Self {
            detections: Mutex::new(results.into_iter().collect()),
        }
    }
}

impl WakeWordDetector for ScriptedKws {
    fn id(&self) -> &'static str {
        "vosk_kws"
    }
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: false,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }
    fn health(&self) -> ProviderHealth {
        ProviderHealth {
            provider_id: "vosk_kws".to_owned(),
            display_name: "Scripted KWS".to_owned(),
            category: ProviderCategory::Kws,
            state: ProviderLifecycleState::Operational,
            capabilities: self.capabilities(),
            latency_ms: Some(1),
            detail: None,
            last_error: None,
        }
    }
    fn detect(
        &self,
        _pcm: &[i16],
        wake_word: &str,
        _sensitivity: f64,
        _policy: ActivationPolicy,
    ) -> Result<KwsDetection, VoiceError> {
        let detected = self
            .detections
            .lock()
            .expect("kws lock")
            .pop_front()
            .unwrap_or(false);
        Ok(KwsDetection {
            detected,
            provider_id: "vosk_kws".to_owned(),
            wake_word: wake_word.to_owned(),
            score: detected.then_some(0.98),
            latency_ms: 2,
            trailing_command_text: None,
        })
    }
    fn reset(&self) {}
}

/// Scripted STT provider returning queued texts deterministically.
struct ScriptedStt {
    transcripts: Mutex<VecDeque<String>>,
    calls: Mutex<usize>,
}

impl ScriptedStt {
    fn new(texts: impl IntoIterator<Item = &'static str>) -> Self {
        Self {
            transcripts: Mutex::new(texts.into_iter().map(str::to_owned).collect()),
            calls: Mutex::new(0),
        }
    }

    fn call_count(&self) -> usize {
        *self.calls.lock().expect("stt calls lock")
    }
}

impl SttProvider for ScriptedStt {
    fn id(&self) -> &'static str {
        "vosk"
    }
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: false,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }
    fn health(&self) -> ProviderHealth {
        ProviderHealth {
            provider_id: "vosk".to_owned(),
            display_name: "Scripted STT".to_owned(),
            category: ProviderCategory::Stt,
            state: ProviderLifecycleState::Operational,
            capabilities: self.capabilities(),
            latency_ms: Some(5),
            detail: None,
            last_error: None,
        }
    }
    fn transcribe(&self, _req: &TranscriptionRequest) -> Result<TranscriptionResult, VoiceError> {
        *self.calls.lock().expect("stt calls lock") += 1;
        let text = self
            .transcripts
            .lock()
            .expect("stt lock")
            .pop_front()
            .unwrap_or_default();
        Ok(TranscriptionResult {
            text,
            confidence: Some(0.96),
            language_detected: Some("pt-BR".to_owned()),
            latency_ms: 8,
            provider_id: "vosk".to_owned(),
        })
    }
    fn transcribe_restricted(
        &self,
        req: &TranscriptionRequest,
        _grammar: &[String],
    ) -> Result<TranscriptionResult, VoiceError> {
        self.transcribe(req)
    }
    fn unload_model(&self) {}
}

fn build_controlled_service(
    timeout_seconds: u32,
    fallback_text: &str,
    kws: Arc<ScriptedKws>,
    stt: Arc<ScriptedStt>,
) -> (VoiceTriggerService, Arc<ManualVoiceClock>) {
    let db = Database::open_in_memory().expect("in-memory db");
    let clock = Arc::new(ManualVoiceClock::new(Instant::now()));
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(MockVoskRecognizer::new("", 0.0)),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    )
    .with_clock(clock.clone());

    let mut settings = svc.repo().get_settings().expect("settings");
    settings.enabled = true;
    settings.wake_word = "Pentelho".to_owned();
    settings.wake_word_provider = "vosk_kws".to_owned();
    settings.activation_policy = "isolated".to_owned();
    settings.stt_provider = "vosk".to_owned();
    settings.wake_word_timeout_seconds = timeout_seconds;
    settings.unrecognized_response_tts = fallback_text.to_owned();
    svc.repo().save_settings(&settings).expect("save settings");
    svc.apply_settings_live(&settings);

    svc.provider_registry().register_kws(kws);
    svc.provider_registry().register_stt(stt);
    (svc, clock)
}

#[test]
fn timeout_bounds_and_default_are_consistent() {
    assert_eq!(DEFAULT_WAKE_WORD_TIMEOUT_SECONDS, 6);
    assert_eq!(MIN_WAKE_WORD_TIMEOUT_SECONDS, 1);
    assert_eq!(MAX_WAKE_WORD_TIMEOUT_SECONDS, 60);
    assert_eq!(clamp_wake_word_timeout(0), Duration::from_secs(1));
    assert_eq!(clamp_wake_word_timeout(12), Duration::from_secs(12));
    assert_eq!(clamp_wake_word_timeout(999), Duration::from_secs(60));
}

#[test]
fn silence_after_greeting_expires_once_and_emits_configured_fallback() {
    let kws = Arc::new(ScriptedKws::new([true]));
    let stt = Arc::new(ScriptedStt::new([]));
    let (svc, clock) = build_controlled_service(6, "não entendi", kws, stt.clone());
    let pcm = vec![500i16; 3200];

    let outcomes = svc
        .evaluate_segmented_utterance_at(
            10,
            Some("uid-10".to_owned()),
            Some("Alice".to_owned()),
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .expect("wake eval");
    let [LiveVoiceOutcome::WakeWordDetected { session_id, .. }] = outcomes.as_slice() else {
        panic!("expected WakeWordDetected, got {outcomes:?}");
    };
    let source = AudioSource::TeamSpeak {
        client_id: 10,
        user_uid: Some("uid-10".to_owned()),
        channel_id: None,
    };

    // Before greeting playback completes, NO timeout deadline exists (even if greeting takes 25s!).
    assert_eq!(svc.next_session_deadline(), None);
    clock.advance(Duration::from_secs(25));
    assert_eq!(svc.expire_due_sessions().expect("sweep"), Vec::new());
    assert_eq!(svc.next_session_deadline(), None);

    // Greeting finishes at t0 + 25s: window opens now for configured 6s -> deadline = t0 + 31s.
    let ack_done_at = clock.get();
    assert!(svc.on_acknowledgement_finished_for_source(&source, Some(*session_id), 6));
    assert_eq!(
        svc.next_session_deadline(),
        Some(ack_done_at + Duration::from_secs(6))
    );

    // 1ms before deadline: still listening, no fallback yet.
    clock.advance(Duration::from_millis(5_999));
    assert_eq!(svc.expire_due_sessions().expect("sweep before"), Vec::new());

    // Exact deadline reached: expires cleanly, emits fallback ONCE, returns to Idle, clears timer.
    clock.advance(Duration::from_millis(1));
    let expired = svc.expire_due_sessions().expect("sweep at deadline");
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].session.session_id, *session_id);
    assert_eq!(
        expired[0].session.close_reason,
        Some(SessionCloseReason::Timeout)
    );
    assert_eq!(expired[0].fallback_text.as_deref(), Some("não entendi"));
    assert_eq!(svc.next_session_deadline(), None);
    assert_eq!(stt.call_count(), 0);

    // Subsequent sweeps NEVER duplicate the fallback.
    clock.advance(Duration::from_secs(10));
    assert_eq!(svc.expire_due_sessions().expect("second sweep"), Vec::new());
}

#[test]
fn valid_command_executes_once_cancels_timer_and_prevents_timeout_fallback() {
    let kws = Arc::new(ScriptedKws::new([true]));
    let stt = Arc::new(ScriptedStt::new(["pausar música"]));
    let (svc, clock) = build_controlled_service(8, "não entendi", kws, stt);
    let pcm = vec![600i16; 3200];
    let source = AudioSource::TeamSpeak {
        client_id: 20,
        user_uid: Some("uid-20".to_owned()),
        channel_id: None,
    };

    let outcomes = svc
        .evaluate_segmented_utterance_at(
            20,
            Some("uid-20".to_owned()),
            Some("Bob".to_owned()),
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .expect("wake");
    let [LiveVoiceOutcome::WakeWordDetected { session_id, .. }] = outcomes.as_slice() else {
        panic!("expected WakeWordDetected, got {outcomes:?}");
    };

    // Greeting completes after 4s; 8s listening window opens.
    let ack_done_at = clock.advance(Duration::from_secs(4));
    assert!(svc.on_acknowledgement_finished_for_source(&source, Some(*session_id), 8));
    assert_eq!(
        svc.next_session_deadline(),
        Some(ack_done_at + Duration::from_secs(8))
    );

    // Echo / stale audio captured BEFORE greeting finished is silently ignored (does NOT close window).
    let stale_outcomes = svc
        .evaluate_segmented_utterance_at(
            20,
            Some("uid-20".to_owned()),
            Some("Bob".to_owned()),
            vec!["todos".to_owned()],
            &pcm,
            ack_done_at.checked_sub(Duration::from_millis(50)).unwrap(),
        )
        .expect("stale audio");
    assert_eq!(stale_outcomes, Vec::new());
    assert!(svc.next_session_deadline().is_some());

    // Fresh valid command inside window executes ONCE and cancels timer immediately.
    let cmd_at = clock.advance(Duration::from_secs(2));
    let cmd_outcomes = svc
        .evaluate_segmented_utterance_at(
            20,
            Some("uid-20".to_owned()),
            Some("Bob".to_owned()),
            vec!["todos".to_owned()],
            &pcm,
            cmd_at,
        )
        .expect("valid command");
    assert!(
        matches!(cmd_outcomes.as_slice(), [LiveVoiceOutcome::Matched(m)] if m.trigger.action == "music.pause"),
        "expected single music.pause match, got {cmd_outcomes:?}"
    );
    assert_eq!(svc.next_session_deadline(), None);

    // Advancing clock past original deadline produces ZERO fallback.
    clock.advance(Duration::from_secs(30));
    assert_eq!(
        svc.expire_due_sessions().expect("post-match sweep"),
        Vec::new()
    );
}

#[test]
fn empty_stt_inside_window_emits_single_fallback_while_idle_never_responds() {
    let kws = Arc::new(ScriptedKws::new([false, true]));
    let stt = Arc::new(ScriptedStt::new(["   "]));
    let (svc, clock) = build_controlled_service(5, "desculpe, não entendi", kws, stt);
    let pcm = vec![400i16; 3200];
    let source = AudioSource::TeamSpeak {
        client_id: 30,
        user_uid: Some("uid-30".to_owned()),
        channel_id: None,
    };

    // 1. Without Wake Word (Idle): NO fallback, NO timer.
    let idle_outcomes = svc
        .evaluate_segmented_utterance_at(
            30,
            Some("uid-30".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .expect("idle eval");
    assert_eq!(
        idle_outcomes,
        vec![LiveVoiceOutcome::Rejected(
            TriggerRejection::WakeWordMissing
        )]
    );
    assert_eq!(svc.next_session_deadline(), None);

    // 2. Active window + empty STT -> single fallback + return to Idle + timer cancelled.
    let wake1 = svc
        .evaluate_segmented_utterance_at(
            30,
            Some("uid-30".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .expect("wake1");
    let [LiveVoiceOutcome::WakeWordDetected { session_id: s1, .. }] = wake1.as_slice() else {
        panic!("expected wake1, got {wake1:?}");
    };
    let t1 = clock.advance(Duration::from_secs(2));
    assert!(svc.on_acknowledgement_finished_for_source(&source, Some(*s1), 5));

    let empty_outcomes = svc
        .evaluate_segmented_utterance_at(
            30,
            Some("uid-30".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            t1 + Duration::from_millis(500),
        )
        .expect("empty stt");
    assert_eq!(
        empty_outcomes,
        vec![
            LiveVoiceOutcome::Rejected(TriggerRejection::EmptyUtterance),
            LiveVoiceOutcome::SpeakFallback {
                text: "desculpe, não entendi".to_owned()
            }
        ]
    );
    assert_eq!(svc.next_session_deadline(), None);
    clock.advance(Duration::from_secs(10));
    assert_eq!(
        svc.expire_due_sessions().expect("no dup after empty"),
        Vec::new()
    );
}

#[test]
fn unknown_command_inside_window_emits_single_fallback_and_returns_idle() {
    let kws = Arc::new(ScriptedKws::new([true]));
    let stt = Arc::new(ScriptedStt::new(["comando completamente desconhecido"]));
    let (svc, clock) = build_controlled_service(5, "desculpe, não entendi", kws, stt);
    let pcm = vec![400i16; 3200];
    let source = AudioSource::TeamSpeak {
        client_id: 31,
        user_uid: Some("uid-31".to_owned()),
        channel_id: None,
    };

    let wake2 = svc
        .evaluate_segmented_utterance_at(
            31,
            Some("uid-31".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .expect("wake2");
    let [LiveVoiceOutcome::WakeWordDetected { session_id: s2, .. }] = wake2.as_slice() else {
        panic!("expected wake2, got {wake2:?}");
    };
    let t2 = clock.advance(Duration::from_secs(2));
    assert!(svc.on_acknowledgement_finished_for_source(&source, Some(*s2), 5));

    let unknown_outcomes = svc
        .evaluate_segmented_utterance_at(
            31,
            Some("uid-31".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            t2 + Duration::from_millis(500),
        )
        .expect("unknown cmd");
    assert_eq!(
        unknown_outcomes,
        vec![
            LiveVoiceOutcome::Rejected(TriggerRejection::NoMatch),
            LiveVoiceOutcome::SpeakFallback {
                text: "desculpe, não entendi".to_owned()
            }
        ]
    );
    assert_eq!(svc.next_session_deadline(), None);
    clock.advance(Duration::from_secs(10));
    assert_eq!(
        svc.expire_due_sessions().expect("no dup after unknown"),
        Vec::new()
    );
}

#[test]
fn isolates_concurrent_users_cancels_failed_ack_and_cleans_disconnect_without_orphan_timers() {
    let kws = Arc::new(ScriptedKws::new([true, true, true]));
    let stt = Arc::new(ScriptedStt::new(["pausar música"]));
    let (svc, clock) = build_controlled_service(5, "não entendi", kws, stt);
    let pcm = vec![500i16; 3200];

    let src_a = AudioSource::TeamSpeak {
        client_id: 1,
        user_uid: Some("uid-a".to_owned()),
        channel_id: None,
    };
    let src_b = AudioSource::TeamSpeak {
        client_id: 2,
        user_uid: Some("uid-b".to_owned()),
        channel_id: None,
    };
    let src_c = AudioSource::TeamSpeak {
        client_id: 3,
        user_uid: Some("uid-c".to_owned()),
        channel_id: None,
    };

    // User A activates at t0, ack finishes at t0 + 1s (deadline t0 + 6s).
    let wake_a = svc
        .evaluate_segmented_utterance_at(
            1,
            Some("uid-a".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .unwrap();
    let [LiveVoiceOutcome::WakeWordDetected { session_id: sa, .. }] = wake_a.as_slice() else {
        panic!("expected wake A");
    };
    clock.advance(Duration::from_secs(1));
    assert!(svc.on_acknowledgement_finished_for_source(&src_a, Some(*sa), 5));

    // User B activates at t0 + 3s, ack finishes at t0 + 4s (deadline t0 + 9s).
    clock.advance(Duration::from_secs(2));
    let wake_b = svc
        .evaluate_segmented_utterance_at(
            2,
            Some("uid-b".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .unwrap();
    let [LiveVoiceOutcome::WakeWordDetected { session_id: sb, .. }] = wake_b.as_slice() else {
        panic!("expected wake B");
    };
    let tb_ack = clock.advance(Duration::from_secs(1));
    assert!(svc.on_acknowledgement_finished_for_source(&src_b, Some(*sb), 5));

    // At t0 + 6s: ONLY User A expires; User B remains active!
    clock.advance(Duration::from_secs(2));
    let expired = svc.expire_due_sessions().expect("expire A");
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].session.session_id, *sa);
    assert_eq!(
        svc.next_session_deadline(),
        Some(tb_ack + Duration::from_secs(5))
    );

    // User B speaks valid command at t0 + 7s -> succeeds cleanly!
    let tb_cmd = clock.advance(Duration::from_secs(1));
    let b_out = svc
        .evaluate_segmented_utterance_at(
            2,
            Some("uid-b".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            tb_cmd,
        )
        .unwrap();
    assert!(matches!(b_out.as_slice(), [LiveVoiceOutcome::Matched(_)]));
    assert_eq!(svc.next_session_deadline(), None);

    // User C activates, but greeting playback FAILS -> cancelled with zero orphan timer,
    // and stale ack completion callback for sc is rejected.
    let wake_c = svc
        .evaluate_segmented_utterance_at(
            3,
            Some("uid-c".to_owned()),
            None,
            vec!["todos".to_owned()],
            &pcm,
            clock.get(),
        )
        .unwrap();
    let [LiveVoiceOutcome::WakeWordDetected { session_id: sc, .. }] = wake_c.as_slice() else {
        panic!("expected wake C");
    };
    let cancelled = svc.cancel_acknowledgement(
        &src_c,
        Some(*sc),
        SessionCloseReason::Error("tts failed".to_owned()),
    );
    assert!(cancelled.is_some());
    assert_eq!(svc.next_session_deadline(), None);
    assert!(!svc.on_acknowledgement_finished_for_source(&src_c, Some(*sc), 5));
    assert_eq!(svc.next_session_deadline(), None);
}

#[test]
fn orchestrator_discards_late_stt_results_and_isolates_transport_disconnects() {
    let mut orch = VoiceSessionOrchestrator::new(4, Duration::from_secs(5), Duration::from_secs(2));
    let t0 = Instant::now();
    let ts_src = AudioSource::TeamSpeak {
        client_id: 7,
        user_uid: Some("uid-7".to_owned()),
        channel_id: None,
    };
    let browser_src = AudioSource::Browser {
        session_id: "sess-1".to_owned(),
        user_id: "web-user".to_owned(),
    };

    // Start TS session S1 -> ack -> Transcribing.
    let s1 = orch
        .on_wake_detected(
            ts_src.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::Isolated,
            true,
            t0,
        )
        .unwrap();
    orch.on_acknowledgement_finished_for_session(
        &ts_src,
        s1.session_id,
        t0 + Duration::from_secs(3),
    )
    .unwrap();
    let frame =
        AudioFrame::canonical_16k(ts_src.clone(), t0 + Duration::from_secs(4), vec![1; 320]);
    orch.begin_transcribing(&frame, t0 + Duration::from_secs(4))
        .unwrap();

    // Start Browser session B1 concurrently.
    let b1 = orch
        .on_wake_detected(
            browser_src.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::Isolated,
            true,
            t0 + Duration::from_secs(4),
        )
        .unwrap();
    orch.on_acknowledgement_finished_for_session(
        &browser_src,
        b1.session_id,
        t0 + Duration::from_secs(5),
    )
    .unwrap();

    // TeamSpeak disconnects while S1 is in Transcribing: S1 cleared, Browser B1 preserved!
    let disconnected = orch.clear_teamspeak_sessions();
    assert_eq!(disconnected.len(), 1);
    assert_eq!(disconnected[0].session_id, s1.session_id);
    assert_eq!(orch.state_for(&ts_src), VoiceSessionState::Idle);
    assert_eq!(
        orch.state_for(&browser_src),
        VoiceSessionState::ListeningCommand
    );
    assert_eq!(orch.next_deadline(), Some(t0 + Duration::from_secs(10)));

    // Late STT result from disconnected S1 is deterministically rejected.
    assert_eq!(
        orch.begin_executing_for_session(&ts_src, s1.session_id),
        Err(SessionTransitionError::NoActiveSession)
    );
    assert_eq!(
        orch.finish_session_for_id(
            &ts_src,
            s1.session_id,
            SessionCloseReason::NoCommandMatched,
            t0 + Duration::from_secs(6)
        ),
        Err(SessionTransitionError::NoActiveSession)
    );

    // Even if user starts a new session S2, late S1 callback/STT cannot affect S2 (SessionMismatch).
    let s2 = orch
        .on_wake_detected(
            ts_src.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::Isolated,
            true,
            t0 + Duration::from_secs(6),
        )
        .unwrap();
    assert_eq!(
        orch.on_acknowledgement_finished_for_session(
            &ts_src,
            s1.session_id,
            t0 + Duration::from_secs(7)
        ),
        Err(SessionTransitionError::SessionMismatch)
    );
    assert_eq!(orch.state_for(&ts_src), VoiceSessionState::Acknowledging);
    assert!(
        orch.on_acknowledgement_finished_for_session(
            &ts_src,
            s2.session_id,
            t0 + Duration::from_secs(7)
        )
        .is_ok()
    );
}
