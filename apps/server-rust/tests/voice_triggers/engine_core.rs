use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use soundbot_server::domain::voice::engine::{
    ActivationPolicy, AudioFormat, AudioFrame, AudioSource, BoundedTtsCache, CachedTtsEntry,
    ProviderCapabilities, ProviderCategory, ProviderLifecycleState, SessionCloseReason,
    SessionTransitionError, SynthesisRequest, TtsCacheKey, VoiceProviderRegistry,
    VoiceSessionOrchestrator, VoiceSessionState, WakeWordDetector,
};
use soundbot_server::domain::voice::tts_commercial::{
    CommercialTtsAdapter, CommercialTtsConfig, CommercialTtsKind, validate_remote_tts_endpoint,
};
use soundbot_server::domain::voice::wake_word::{VoskWakeWordDetector, evaluate_wake_word_text};
use soundbot_server::domain::voice::whisper::is_repetitive_hallucination;
use uuid::Uuid;

use super::MockVoskRecognizer;

#[test]
fn stage1_domain_engine_has_zero_direct_infrastructure_dependencies() {
    let engine_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/domain/voice/engine");
    let forbidden = [
        "infrastructure::teamspeak",
        "infrastructure::db",
        "axum::",
        "rusqlite::",
        "whisper_rs",
        "earshot",
        "std::process::Command",
        "tokio::process::Command",
    ];

    let entries = fs::read_dir(&engine_dir).expect("read engine dir");
    let mut checked = 0usize;
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let content = fs::read_to_string(&path).expect("read engine source");
        let code_only: String = content
            .lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                !trimmed.starts_with("//")
            })
            .collect::<Vec<_>>()
            .join("\n");
        for token in forbidden {
            assert!(
                !code_only.contains(token),
                "pure domain file {} must not depend directly on `{token}`",
                path.display()
            );
        }
        checked += 1;
    }
    assert!(
        checked >= 5,
        "expected at least 5 pure-domain files in src/domain/voice/engine"
    );
}

#[test]
fn stage2_registry_tracks_explicit_provider_lifecycle_states() {
    let registry = VoiceProviderRegistry::new();
    registry.register_metadata(
        ProviderCategory::Stt,
        "whisper",
        "Whisper.cpp Offline",
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: true,
            commercial_opt_in: false,
            languages: vec!["auto".to_owned(), "pt".to_owned(), "en".to_owned()],
            sample_rates_hz: vec![16_000],
        },
    );

    let initial = registry
        .health_for(ProviderCategory::Stt, "whisper")
        .expect("registered provider");
    assert_eq!(initial.state, ProviderLifecycleState::Registered);

    assert!(registry.set_state(
        ProviderCategory::Stt,
        "whisper",
        ProviderLifecycleState::Operational,
        Some("ggml-base-q5_1.bin loaded".to_owned()),
        None,
    ));

    let op = registry
        .health_for(ProviderCategory::Stt, "whisper")
        .expect("operational provider");
    assert_eq!(op.state, ProviderLifecycleState::Operational);
    assert_eq!(op.detail.as_deref(), Some("ggml-base-q5_1.bin loaded"));

    assert!(registry.set_state(
        ProviderCategory::Stt,
        "whisper",
        ProviderLifecycleState::Failed,
        None,
        Some("model validation failed".to_owned()),
    ));
    let failed = registry
        .health_for(ProviderCategory::Stt, "whisper")
        .expect("failed provider");
    assert_eq!(failed.state, ProviderLifecycleState::Failed);
    assert_eq!(
        failed.last_error.as_deref(),
        Some("model validation failed")
    );
    assert_eq!(registry.health_snapshot().len(), 1);
}

#[test]
fn stage5_session_orchestrator_isolated_lifecycle_and_stale_audio_rejection() {
    let mut orchestrator =
        VoiceSessionOrchestrator::new(4, Duration::from_secs(6), Duration::from_millis(1500));
    let t0 = Instant::now();
    let source = AudioSource::TeamSpeak {
        client_id: 42,
        user_uid: Some("uid-42".to_owned()),
        channel_id: Some("10".to_owned()),
    };

    // 1. Wake word detected -> enters Acknowledging
    let snap = orchestrator
        .on_wake_detected(
            source.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::Isolated,
            true,
            t0,
        )
        .expect("start session");
    assert_eq!(snap.state, VoiceSessionState::Acknowledging);

    // 2. Audio captured while bot is acknowledging must NOT be accepted for transcription
    let frame_during_ack = AudioFrame::canonical_16k(
        source.clone(),
        t0 + Duration::from_millis(200),
        vec![100i16; 320],
    );
    assert_eq!(frame_during_ack.duration_ms(), 20);
    assert!(
        orchestrator
            .begin_transcribing(&frame_during_ack, t0 + Duration::from_millis(250))
            .is_err()
    );

    // 3. Acknowledgment finishes at t0 + 900ms -> enters ListeningCommand
    let ack_done_at = t0 + Duration::from_millis(900);
    let snap = orchestrator
        .on_acknowledgement_finished(&source, ack_done_at)
        .expect("ack completed");
    assert_eq!(snap.state, VoiceSessionState::ListeningCommand);

    // 4. Stale audio captured BEFORE ack finished is rejected
    assert!(frame_during_ack.is_stale_for(ack_done_at));
    let stale_err = orchestrator
        .begin_transcribing(&frame_during_ack, ack_done_at + Duration::from_millis(100))
        .expect_err("stale audio must be rejected");
    assert_eq!(stale_err, SessionTransitionError::StaleAudio);

    // 5. Fresh audio captured AFTER ack finished is accepted -> Transcribing -> Executing
    let fresh_frame = AudioFrame::canonical_16k(
        source.clone(),
        ack_done_at + Duration::from_millis(150),
        vec![200i16; 320],
    );
    let snap = orchestrator
        .begin_transcribing(&fresh_frame, ack_done_at + Duration::from_millis(400))
        .expect("fresh audio accepted");
    assert_eq!(snap.state, VoiceSessionState::Transcribing);

    let snap = orchestrator
        .begin_executing(&source)
        .expect("first command executes");
    assert_eq!(snap.state, VoiceSessionState::Executing);
    assert_eq!(snap.executed_commands, 1);

    // 6. Second command in the same activation is rejected (1 command per activation)
    assert_eq!(
        orchestrator.begin_executing(&source),
        Err(SessionTransitionError::DuplicateCommandExecution)
    );

    // 7. Complete session -> Cooldown -> expires to Idle
    let done_at = ack_done_at + Duration::from_secs(1);
    let snap = orchestrator
        .finish_session(&source, SessionCloseReason::Completed, done_at)
        .expect("finish session");
    assert_eq!(snap.state, VoiceSessionState::Cooldown);

    // Cannot immediately re-activate during cooldown
    assert_eq!(
        orchestrator.on_wake_detected(
            source.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::Isolated,
            true,
            done_at + Duration::from_millis(200),
        ),
        Err(SessionTransitionError::InCooldown)
    );

    // After cooldown expires, session is swept cleanly
    orchestrator.sweep_expired(done_at + Duration::from_secs(2));
    assert_eq!(orchestrator.active_snapshots().len(), 0);
}

#[test]
fn stage5_session_orchestrator_isolates_users_origins_and_cleans_up_timeouts() {
    let mut orchestrator =
        VoiceSessionOrchestrator::new(2, Duration::from_secs(5), Duration::from_millis(500));
    let t0 = Instant::now();
    let ts_user = AudioSource::TeamSpeak {
        client_id: 1,
        user_uid: Some("u1".to_owned()),
        channel_id: Some("1".to_owned()),
    };
    let browser_user = AudioSource::Browser {
        session_id: "sess-1".to_owned(),
        user_id: "u1".to_owned(),
    };
    let third_user = AudioSource::HttpUpload {
        request_id: "req-9".to_owned(),
    };

    assert_ne!(ts_user.isolation_key(), browser_user.isolation_key());

    orchestrator
        .on_wake_detected(
            ts_user.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::SinglePhrase,
            false,
            t0,
        )
        .expect("ts session");
    orchestrator
        .on_wake_detected(
            browser_user.clone(),
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::SinglePhrase,
            false,
            t0,
        )
        .expect("browser session");

    // Max concurrent sessions = 2 rejects a 3rd simultaneous session
    assert_eq!(
        orchestrator.on_wake_detected(
            third_user,
            Uuid::new_v4(),
            "whisper".to_owned(),
            ActivationPolicy::SinglePhrase,
            false,
            t0,
        ),
        Err(SessionTransitionError::TooManyConcurrentSessions { max: 2 })
    );

    // Clearing TeamSpeak sessions preserves Browser session
    let cleared = orchestrator.clear_teamspeak_sessions();
    assert_eq!(cleared.len(), 1);
    assert_eq!(orchestrator.active_snapshots().len(), 1);
    assert_eq!(orchestrator.active_snapshots()[0].source, browser_user);

    // Timeout sweep closes expired ListeningCommand session cleanly
    let timed_out = orchestrator.sweep_expired(t0 + Duration::from_secs(6));
    assert_eq!(timed_out.len(), 1);
    assert_eq!(timed_out[0].close_reason, Some(SessionCloseReason::Timeout));
    assert_eq!(orchestrator.active_snapshots().len(), 0);
}

#[test]
fn stage7_bounded_tts_cache_hashes_text_and_evicts_under_limits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let f1 = dir.path().join("a.wav");
    let f2 = dir.path().join("b.wav");
    let f3 = dir.path().join("c.wav");
    fs::write(&f1, [1u8; 600]).expect("write f1");
    fs::write(&f2, [2u8; 600]).expect("write f2");
    fs::write(&f3, [3u8; 600]).expect("write f3");

    let mut cache = BoundedTtsCache::new(2, 1200);

    let req = |text: &str| SynthesisRequest {
        text: text.to_owned(),
        provider_id: "piper".to_owned(),
        model_id: "pt-BR-razo-medium".to_owned(),
        voice: "pt-BR-razo-medium".to_owned(),
        language: "pt-BR".to_owned(),
        speaker_id: None,
        speed: 1.0,
        volume: 80,
    };

    let k1 = TtsCacheKey::from_request(&req("Como posso ajudar?"));
    // Raw text must never appear in the cache key hash
    assert!(!k1.text_sha256.contains("Como"));
    assert_eq!(k1.text_sha256.len(), 64);

    let k2 = TtsCacheKey::from_request(&req("Pausando a música."));
    let k3 = TtsCacheKey::from_request(&req("Retomando."));

    cache.insert(
        k1.clone(),
        CachedTtsEntry {
            wav_path: f1,
            format: AudioFormat::CANONICAL_VOICE_16K_MONO,
            size_bytes: 600,
        },
    );
    cache.insert(
        k2.clone(),
        CachedTtsEntry {
            wav_path: f2,
            format: AudioFormat::CANONICAL_VOICE_16K_MONO,
            size_bytes: 600,
        },
    );
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.total_bytes(), 1200);
    assert!(cache.get(&k1).is_some());

    // Inserting k3 (600 bytes) exceeds both max_entries (2) and max_total_bytes (1200), evicting oldest (k1)
    cache.insert(
        k3.clone(),
        CachedTtsEntry {
            wav_path: f3,
            format: AudioFormat::CANONICAL_VOICE_16K_MONO,
            size_bytes: 600,
        },
    );
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.total_bytes(), 1200);
    assert!(cache.get(&k1).is_none());
    assert!(cache.get(&k2).is_some());
    assert!(cache.get(&k3).is_some());
}

#[test]
fn stage4_kws_rejects_unknown_confidence_and_casual_sentences_and_false_positives() {
    // 1. Unknown/missing confidence (0.0) MUST NEVER be accepted even when text matches
    let zero_conf_rec = Arc::new(MockVoskRecognizer::new("pentelho", 0.0));
    let detector = VoskWakeWordDetector::new(zero_conf_rec);
    let res = detector
        .detect(&[0i16; 320], "Pentelho", 0.70, ActivationPolicy::Isolated)
        .expect("detect");
    assert!(!res.detected, "unknown/zero confidence must be rejected");
    assert!(res.score.is_none());

    // 2. Isolated policy (default): accepts exact "Pentelho", rejects single-phrase & casual speech
    assert_eq!(
        evaluate_wake_word_text("Pentelho", "Pentelho", ActivationPolicy::Isolated),
        (true, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "Pentelho toca musica Queen",
            "Pentelho",
            ActivationPolicy::Isolated
        ),
        (false, None)
    );

    // 3. SinglePhrase policy: accepts leading prefix, rejects middle/end of casual sentences
    assert_eq!(
        evaluate_wake_word_text(
            "Pentelho toca musica Queen",
            "Pentelho",
            ActivationPolicy::SinglePhrase
        ),
        (true, Some("toca musica queen".to_owned()))
    );
    for casual_or_similar in [
        "eu falei pentelho ontem no trabalho",
        "olha aquele pentelho",
        "papinho",
        "pente",
        "telhado",
        "olha aqui papinho o frio foi decline a frente",
    ] {
        assert_eq!(
            evaluate_wake_word_text(casual_or_similar, "Pentelho", ActivationPolicy::Isolated),
            (false, None),
            "isolated mode must reject `{casual_or_similar}`"
        );
        assert_eq!(
            evaluate_wake_word_text(
                casual_or_similar,
                "Pentelho",
                ActivationPolicy::SinglePhrase
            ),
            (false, None),
            "single-phrase mode must reject `{casual_or_similar}`"
        );
    }

    // 4. Verify vosk.rs no longer contains artificial 100% confidence fallback
    let vosk_src =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/domain/voice/vosk.rs"))
            .expect("read vosk.rs");
    assert!(
        !vosk_src.contains("conf = 1.0 if text else 0.0"),
        "artificial 100% confidence fallback must remain permanently removed"
    );
}

#[test]
fn stage6_whisper_hallucination_filter_and_hardened_prompt() {
    assert!(is_repetitive_hallucination(
        "eu sou o meu amigo, eu sou o meu amigo, eu sou o meu amigo"
    ));
    assert!(is_repetitive_hallucination(
        "obrigado por assistir obrigado por assistir obrigado por assistir"
    ));
    assert!(!is_repetitive_hallucination(
        "tocar música Queen Bohemian Rhapsody"
    ));
    assert!(!is_repetitive_hallucination("pausar a música"));

    let service_src = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/domain/voice/service.rs"),
    )
    .expect("read service.rs");
    assert!(
        !service_src.contains("\"{}, tocar música"),
        "Whisper initial_prompt must never inject the wake word"
    );
}

#[test]
fn stage8_commercial_tts_disabled_by_default_redacts_secrets_and_blocks_ssrf() {
    use soundbot_server::domain::voice::engine::TtsProvider;

    for kind in [
        CommercialTtsKind::ElevenLabs,
        CommercialTtsKind::AzureSpeech,
        CommercialTtsKind::AmazonPolly,
        CommercialTtsKind::CustomRemote,
    ] {
        let adapter = CommercialTtsAdapter::disabled(kind);
        assert_eq!(adapter.health().state, ProviderLifecycleState::Unavailable);
        assert!(adapter.capabilities().commercial_opt_in);
        assert!(!adapter.capabilities().offline);
        assert!(adapter.is_ready().is_err());
    }

    let cfg = CommercialTtsConfig {
        enabled: true,
        endpoint_url: "https://api.elevenlabs.io/v1/text-to-speech".to_owned(),
        api_key: Some("sk-super-secret-key-999".to_owned()),
        ..Default::default()
    };
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("sk-super-secret-key-999"));
    assert!(dbg.contains("[REDACTED]"));

    for bad_url in [
        "http://api.elevenlabs.io/v1/tts",
        "https://localhost/tts",
        "https://127.0.0.1/tts",
        "https://169.254.169.254/latest/meta-data",
        "https://10.0.0.5/tts",
        "https://192.168.1.10/tts",
    ] {
        assert!(
            validate_remote_tts_endpoint(bad_url).is_err(),
            "SSRF guard must block `{bad_url}`"
        );
    }
    assert!(validate_remote_tts_endpoint("https://api.elevenlabs.io/v1/text-to-speech").is_ok());
}

#[test]
fn stage9_model_manager_safe_rollback_active_delete_guard_and_storage_summary() {
    use soundbot_server::domain::voice::engine::{
        ModelLifecycleStatus, ModelManager, ModelManifest,
    };

    let mut mgr = ModelManager::new();
    let mk_manifest = |id: &str, bytes: u64| ModelManifest {
        schema_version: 1,
        id: id.to_owned(),
        name: id.to_owned(),
        description: "Whisper GGML".to_owned(),
        category: ProviderCategory::Stt,
        provider: "whisper".to_owned(),
        architecture: "whisper-ggml".to_owned(),
        version: "1.0".to_owned(),
        format: "ggml".to_owned(),
        languages: vec!["pt".to_owned(), "en".to_owned()],
        sample_rate_hz: Some(16_000),
        quantization: Some("q5_1".to_owned()),
        required_files: vec![id.to_owned()],
        optional_files: vec![],
        sha256: None,
        disk_bytes: bytes,
        estimated_ram_mb: Some(256),
        license: "MIT".to_owned(),
        commercial_restrictions: None,
        supported_arches: vec!["aarch64".to_owned(), "x86_64".to_owned()],
    };

    mgr.register_manifest(
        mk_manifest("ggml-base-q5_1.bin", 60_000_000),
        ModelLifecycleStatus::Active,
        None,
    );
    mgr.register_manifest(
        mk_manifest("ggml-corrupt.bin", 1024),
        ModelLifecycleStatus::Installed,
        None,
    );
    mgr.register_manifest(
        mk_manifest("ggml-tiny.bin", 75_000_000),
        ModelLifecycleStatus::Installed,
        None,
    );

    // Active model deletion is blocked
    assert!(
        mgr.ensure_deletable(ProviderCategory::Stt, "ggml-base-q5_1.bin")
            .is_err()
    );
    assert!(
        mgr.ensure_deletable(ProviderCategory::Stt, "ggml-tiny.bin")
            .is_ok()
    );

    // Switching to corrupt model fails validation and safely rolls back to ggml-base-q5_1.bin
    let err = mgr
        .switch_active_model(ProviderCategory::Stt, "ggml-corrupt.bin", |_| {
            Err("GGML magic inválido".to_owned())
        })
        .expect_err("corrupt model must fail");
    assert!(err.technical_details.contains("GGML"));
    assert_eq!(err.code, "model_invalid");
    assert_eq!(err.model.as_deref(), Some("ggml-corrupt.bin"));
    assert_eq!(
        mgr.active_model_id(ProviderCategory::Stt),
        Some("ggml-base-q5_1.bin")
    );

    let original = soundbot_server::domain::voice::engine::VoiceError::recoverable(
        "whisper",
        "Timeout no worker isolado",
    );
    let preserved = mgr
        .switch_active_model_with_diagnostic(ProviderCategory::Stt, "ggml-corrupt.bin", |_| {
            Err(original.clone())
        })
        .unwrap_err();
    assert_eq!(preserved.correlation_id, original.correlation_id);
    assert_eq!(preserved.code, original.code);
    assert_eq!(preserved.technical_details, original.technical_details);

    // Switching to valid model succeeds and demotes previous active to Installed
    let activated = mgr
        .switch_active_model(ProviderCategory::Stt, "ggml-tiny.bin", |_| Ok(()))
        .expect("valid switch");
    assert_eq!(activated.status, ModelLifecycleStatus::Active);
    assert_eq!(
        mgr.active_model_id(ProviderCategory::Stt),
        Some("ggml-tiny.bin")
    );

    let summary = mgr.storage_summary();
    assert_eq!(summary.installed_count, 2); // base + tiny (corrupt is Failed)
    assert_eq!(summary.active_count, 1);
    assert_eq!(summary.total_bytes, 135_000_000);
}

#[test]
fn stage11_worker_supervisor_classifies_native_signals_and_trips_circuit_breaker() {
    use soundbot_server::domain::voice::engine::{
        WorkerLifecycleState, WorkerSupervisor, WorkerSupervisorPolicy, classify_exit_signal,
    };

    assert_eq!(
        classify_exit_signal(132),
        Some("SIGILL (illegal CPU instruction)")
    );
    assert_eq!(
        classify_exit_signal(137),
        Some("SIGKILL (killed / possible OOM)")
    );
    assert_eq!(
        classify_exit_signal(139),
        Some("SIGSEGV (segmentation fault)")
    );

    let policy = WorkerSupervisorPolicy {
        max_restarts_in_window: 3,
        restart_window: Duration::from_secs(60),
        backoff_base: Duration::from_millis(500),
        backoff_max: Duration::from_secs(4),
        circuit_cooldown: Duration::from_secs(10),
    };
    let mut sup = WorkerSupervisor::new("whisper-worker", policy);
    let t0 = Instant::now();
    sup.mark_ready();
    assert!(sup.can_accept_work(t0));

    // 1st crash -> 500ms backoff
    let d1 = sup.record_crash(
        Some(132),
        "illegal instruction",
        t0 + Duration::from_secs(1),
    );
    assert_eq!(d1, Some(Duration::from_millis(500)));
    assert_eq!(sup.snapshot().state, WorkerLifecycleState::Restarting);
    assert_eq!(
        sup.snapshot().last_signal_name.as_deref(),
        Some("SIGILL (illegal CPU instruction)")
    );

    // 2nd crash -> 1000ms backoff
    let d2 = sup.record_crash(Some(139), "segfault", t0 + Duration::from_secs(2));
    assert_eq!(d2, Some(Duration::from_secs(1)));

    // 3rd crash within window -> circuit opens
    let d3 = sup.record_crash(Some(137), "oom kill", t0 + Duration::from_secs(3));
    assert_eq!(d3, None);
    assert_eq!(sup.snapshot().state, WorkerLifecycleState::CircuitOpen);
    assert!(!sup.can_accept_work(t0 + Duration::from_secs(5)));

    // After cooldown expires -> circuit closes and allows controlled recovery
    assert!(sup.can_accept_work(t0 + Duration::from_secs(14)));
    assert_eq!(sup.snapshot().state, WorkerLifecycleState::Starting);
    sup.mark_ready();
    assert_eq!(sup.snapshot().state, WorkerLifecycleState::Ready);
    assert_eq!(sup.snapshot().consecutive_crashes, 0);
}

#[test]
fn stage2_pcm_and_wav_converter_resamples_48k_stereo_to_16k_mono_and_rejects_corrupt_headers() {
    use soundbot_server::domain::voice::engine::{
        convert_pcm_to_16k_mono, parse_wav_to_canonical_16k_mono,
    };

    // 48 kHz stereo (0.5 s = 24000 frames = 48000 interleaved samples) -> 16 kHz mono (8000 samples)
    let stereo_48k: Vec<i16> = (0..48_000)
        .map(|i| if i % 2 == 0 { 1000i16 } else { 3000i16 })
        .collect();
    let mono_16k = convert_pcm_to_16k_mono(&stereo_48k, 48_000, 2).expect("convert 48k stereo");
    assert_eq!(mono_16k.len(), 8_000);
    assert_eq!(mono_16k[100], 2000);

    // Rejects unsupported sample rates & channel counts
    assert!(convert_pcm_to_16k_mono(&[0i16; 16], 4_000, 1).is_err());
    assert!(convert_pcm_to_16k_mono(&[0i16; 16], 16_000, 6).is_err());

    // Build a valid 16 kHz mono 16-bit PCM WAV in memory
    let num_samples = 1600u32; // 100 ms
    let data_bytes = num_samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&16_000u32.to_le_bytes()); // 16 kHz
    wav.extend_from_slice(&32_000u32.to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // 16 bits
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);

    let (parsed, fmt) = parse_wav_to_canonical_16k_mono(&wav).expect("valid wav");
    assert_eq!(parsed.len(), 1600);
    assert_eq!(fmt.sample_rate_hz, 16_000);
    assert_eq!(fmt.channels, 1);

    // Rejects corrupt/non-WAV bytes
    assert!(parse_wav_to_canonical_16k_mono(b"not a wav file").is_err());
}

#[test]
fn stage11_supervised_ipc_worker_handles_ping_timeout_and_crash_recovery() {
    use std::process::Command;

    use serde::{Deserialize, Serialize};
    use soundbot_server::domain::voice::engine::{WorkerLifecycleState, WorkerSupervisorPolicy};
    use soundbot_server::domain::voice::worker_ipc::SupervisedIpcWorker;

    #[derive(Serialize)]
    struct PingReq {
        op: &'static str,
    }
    #[derive(Debug, Deserialize)]
    struct PingResp {
        ok: bool,
    }

    let policy = WorkerSupervisorPolicy {
        max_restarts_in_window: 2,
        restart_window: Duration::from_secs(60),
        backoff_base: Duration::from_millis(50),
        backoff_max: Duration::from_millis(200),
        circuit_cooldown: Duration::from_secs(10),
    };
    let mut worker = SupervisedIpcWorker::new("test-ipc", policy, Duration::from_millis(500));

    // 1. Spawn a real persistent NDJSON echo worker via /bin/sh and send 2 requests on the SAME process
    worker
        .ensure_started(|| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args([
                "-c",
                "while IFS= read -r line; do echo '{\"ok\":true}'; done",
            ]);
            cmd
        })
        .expect("start persistent worker");
    assert!(worker.is_running());

    let r1: PingResp = worker
        .request(&PingReq { op: "ping" }, None)
        .expect("first ipc roundtrip");
    let r2: PingResp = worker
        .request(&PingReq { op: "ping" }, None)
        .expect("second ipc roundtrip on same resident process");
    assert!(r1.ok && r2.ok);
    worker.stop();
    assert!(!worker.is_running());

    // 2. Hung worker hits per-request timeout, is killed cleanly, and records crash in supervisor
    worker
        .ensure_started(|| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "sleep 5"]);
            cmd
        })
        .expect("start hung worker");
    let err = worker
        .request::<PingReq, PingResp>(&PingReq { op: "ping" }, Some(Duration::from_millis(120)))
        .expect_err("hung worker must time out");
    let diagnostic = err.into_voice_error("test-ipc", "worker", None, None);
    assert_eq!(diagnostic.code, "timeout");
    assert!(diagnostic.technical_details.contains("Timeout"));
    assert!(!worker.is_running());
    assert_eq!(worker.health().consecutive_crashes, 1);
    assert_eq!(worker.health().state, WorkerLifecycleState::Restarting);
}

#[test]
fn stage4_kws_model_import_validates_extension_blocks_traversal_and_writes_atomically() {
    use soundbot_server::domain::voice::models::import_kws_model_bytes;

    let dir = tempfile::tempdir().expect("tempdir");

    // Path traversal & invalid extensions rejected
    assert!(import_kws_model_bytes(dir.path(), "../evil.rpw", b"data").is_err());
    assert!(import_kws_model_bytes(dir.path(), "pentelho.exe", b"data").is_err());
    assert!(import_kws_model_bytes(dir.path(), "pentelho.rpw", b"").is_err());

    // Import only a validated, executable acoustic template; never accept arbitrary legacy bytes.
    assert!(import_kws_model_bytes(dir.path(), "pentelho.rpw", b"RPW-MODEL-DATA").is_err());
    assert!(import_kws_model_bytes(dir.path(), "pentelho.onnx", b"invalid").is_err());
    assert!(import_kws_model_bytes(dir.path(), "pentelho.wav", b"invalid").is_err());
    let pcm = super::generate_speech_and_silence_pcm();
    let raw: Vec<_> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let wav = soundbot_server::domain::voice::tts_commercial::normalize_remote_audio_to_wav(
        CommercialTtsKind::AmazonPolly,
        &raw,
    )
    .unwrap()
    .0;
    let info =
        import_kws_model_bytes(dir.path(), "pentelho.wav", &wav).expect("import validated WAV");
    assert_eq!(info.id, "pentelho.wav");
    assert_eq!(info.provider, "native_kws");
    assert_eq!(info.kind, "kws");
    assert!(dir.path().join("models/kws/pentelho.wav").is_file());
    assert!(!dir.path().join("models/kws/pentelho.wav.part").exists());
    let service = soundbot_server::domain::voice::service::VoiceTriggerService::new(
        soundbot_server::infrastructure::db::Database::open_in_memory().unwrap(),
        dir.path(),
    );
    service
        .switch_active_model(dir.path(), ProviderCategory::Kws, "pentelho.wav")
        .unwrap();
    assert_eq!(
        service.repo().get_settings().unwrap().wake_word_model,
        "pentelho.wav"
    );
    assert!(
        service
            .switch_active_model(dir.path(), ProviderCategory::Kws, "missing.wav")
            .is_err()
    );
    assert_eq!(
        service.repo().get_settings().unwrap().wake_word_model,
        "pentelho.wav"
    );
}

#[test]
fn stage11_isolated_whisper_worker_survives_sigkill_and_recovers() {
    use soundbot_server::domain::voice::engine::WorkerLifecycleState;
    use soundbot_server::domain::voice::whisper::{WhisperRecognizer, WhisperTranscribeOptions};

    let dir = tempfile::tempdir().expect("tempdir");
    let server_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_soundbot-server"));
    let rec = WhisperRecognizer::with_worker_binary(dir.path().to_path_buf(), server_bin);
    assert!(rec.is_isolated());

    // 1. Spawn isolated `soundbot-server --whisper-worker` and verify ping succeeds.
    rec.ping_worker().expect("initial worker ping");
    let pid1 = rec.worker_pid().expect("worker pid must exist");
    // Second ping reuses the SAME persistent worker PID (resident across calls).
    rec.ping_worker().expect("second worker ping");
    assert_eq!(rec.worker_pid(), Some(pid1));

    // 2. Simulate fatal native crash / OOM (`SIGKILL`) on the child worker process.
    let kill_status = std::process::Command::new("kill")
        .args(["-9", &pid1.to_string()])
        .status()
        .expect("kill -9 worker");
    assert!(kill_status.success());
    std::thread::sleep(Duration::from_millis(40));

    // 3. Next request detects dead worker without crashing the main process, records SIGKILL (137).
    let err = rec
        .ping_worker()
        .expect_err("ping after SIGKILL must return recoverable error");
    let diagnostic = err.into_voice_error("whisper", "stt", None, None);
    assert_eq!(diagnostic.code, "worker_failed");
    assert!(diagnostic.technical_details.contains("Worker IPC"));
    assert!(diagnostic.technical_details.contains("SIGKILL"));
    let health = rec.worker_health();
    assert_eq!(health.state, WorkerLifecycleState::Restarting);
    assert_eq!(health.consecutive_crashes, 1);
    assert_eq!(
        health.last_signal_name.as_deref(),
        Some("SIGKILL (killed / possible OOM)")
    );

    // 4. Subsequent request automatically spawns a brand-new healthy worker PID!
    rec.ping_worker().expect("worker must auto-recover");
    let pid2 = rec.worker_pid().expect("new worker pid");
    assert_ne!(pid1, pid2);

    // 5. Silence guard still returns cleanly without crashing the worker.
    let silent = vec![0i16; 16_000];
    let hyp = rec
        .transcribe_pcm(&silent, &WhisperTranscribeOptions::default())
        .expect("silence ok");
    assert_eq!(hyp.text, "");
}

#[test]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn stage3_and_4_energy_vad_and_native_acoustic_kws_pentelho_validation() {
    use soundbot_server::domain::voice::engine::{
        ActivationPolicy, AudioFrame, AudioSource, ProviderLifecycleState, VadProvider,
        WakeWordDetector,
    };
    use soundbot_server::domain::voice::kws_native::NativeAcousticKwsDetector;
    use soundbot_server::domain::voice::vad::EnergyVadSegmenter;

    // 1. EnergyVadSegmenter ignores pure silence and segments voiced audio cleanly.
    let mut evad = EnergyVadSegmenter::default();
    assert_eq!(evad.id(), "energy_vad");
    assert_eq!(evad.health().state, ProviderLifecycleState::Operational);
    let src = AudioSource::TestFixture {
        label: "energy-vad".to_owned(),
    };
    let t0 = Instant::now();
    assert_eq!(
        evad.push_frame(&AudioFrame::canonical_16k(
            src.clone(),
            t0,
            vec![0i16; 16_000]
        ))
        .len(),
        0
    );
    let mut voiced: Vec<i16> = (0..8_000)
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            ((2.0 * std::f64::consts::PI * 350.0 * t).sin() * 9_000.0) as i16
        })
        .collect();
    voiced.resize(voiced.len() + 12_000, 0);
    let segs = evad.push_frame(&AudioFrame::canonical_16k(src, t0, voiced));
    assert_eq!(segs.len(), 1);

    // 2. NativeAcousticKwsDetector: honest Unavailable before enrollment.
    let kws = NativeAcousticKwsDetector::with_templates(Vec::new());
    assert_eq!(kws.id(), "native_kws");
    assert_eq!(kws.health().state, ProviderLifecycleState::Unavailable);

    // Synthesize a 3-syllable formant-like acoustic signature for "pen-te-lho" (~600 ms).
    let synth_syllables = |freqs: [f64; 3], scale: f64, dur_samples: usize| -> Vec<i16> {
        let mut out = vec![0i16; 1_600]; // 100ms leading silence
        let per = dur_samples / 3;
        for (idx, &f0) in freqs.iter().enumerate() {
            for i in 0..per {
                let t = (idx * per + i) as f64 / 16_000.0;
                let s = (2.0 * std::f64::consts::PI * f0 * t).sin() * 0.6
                    + (2.0 * std::f64::consts::PI * (f0 * 2.1) * t).sin() * 0.3
                    + (2.0 * std::f64::consts::PI * (f0 * 3.4) * t).sin() * 0.1;
                out.push((s * 12_000.0 * scale) as i16);
            }
        }
        out.resize(out.len() + 1_600, 0);
        out
    };

    let pentelho_ref = synth_syllables([420.0, 680.0, 310.0], 1.0, 9_600);
    assert!(kws.enroll_pcm("pentelho_1", "Pentelho", &pentelho_ref));
    assert_eq!(kws.health().state, ProviderLifecycleState::Operational);

    // Positive: same phonetic contour at different volume & slight tempo variation.
    let pentelho_live = synth_syllables([425.0, 675.0, 315.0], 0.65, 10_200);
    let pos = kws
        .detect(&pentelho_live, "Pentelho", 0.72, ActivationPolicy::Isolated)
        .expect("positive detect");
    assert!(
        pos.detected && pos.score.unwrap_or(0.0) >= 0.72,
        "expected positive Pentelho match, got {pos:?}"
    );

    // Negative 1: pure silence -> rejected.
    let neg_silence = kws
        .detect(
            &vec![0i16; 12_000],
            "Pentelho",
            0.72,
            ActivationPolicy::Isolated,
        )
        .expect("silence detect");
    assert!(!neg_silence.detected);

    // Negative 2: completely different spectral contour -> rejected.
    let neg_other = synth_syllables([1_900.0, 220.0, 2_400.0], 0.9, 9_600);
    let neg_res = kws
        .detect(&neg_other, "Pentelho", 0.72, ActivationPolicy::Isolated)
        .expect("negative detect");
    assert!(
        !neg_res.detected,
        "expected negative utterance rejected, got {neg_res:?}"
    );
}

#[tokio::test]
async fn stage8_commercial_tts_real_http_transport_writes_wav_and_redacts_errors() {
    use axum::http::HeaderMap;
    use axum::routing::post;
    use soundbot_server::domain::voice::engine::{SynthesisRequest, TtsProvider};
    use soundbot_server::domain::voice::tts_commercial::{
        CommercialTtsAdapter, CommercialTtsConfig, CommercialTtsKind,
    };

    let mut wav_bytes = Vec::from(b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x00\x00\x00\x00");
    wav_bytes.extend_from_slice(&[0u8; 64]);
    let wav_for_handler = wav_bytes.clone();

    let app = axum::Router::new().route(
        "/tts/{voice}",
        post(move |headers: HeaderMap| {
            let payload = wav_for_handler.clone();
            async move {
                let key = headers
                    .get("xi-api-key")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if key == "sk-test-valid" {
                    (axum::http::StatusCode::OK, payload)
                } else {
                    (
                        axum::http::StatusCode::UNAUTHORIZED,
                        b"unauthorized".to_vec(),
                    )
                }
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local mock tts server");
    let addr = listener.local_addr().expect("local addr");
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let out_dir = tempfile::tempdir().expect("tempdir");
    let adapter = CommercialTtsAdapter::new(
        CommercialTtsKind::ElevenLabs,
        CommercialTtsConfig {
            enabled: true,
            endpoint_url: format!("http://{addr}/tts"),
            api_key: Some("sk-test-valid".to_owned()),
            region: None,
            voice_id: Some("voice-br".to_owned()),
            timeout_ms: 5_000,
        },
    )
    .with_output_dir(out_dir.path().to_path_buf())
    .with_local_test_transport();

    let req = SynthesisRequest {
        text: "Tocando música no YouTube.".to_owned(),
        provider_id: "elevenlabs".to_owned(),
        model_id: "eleven_multilingual_v2".to_owned(),
        voice: "voice-br".to_owned(),
        language: "pt-BR".to_owned(),
        speaker_id: None,
        speed: 1.0,
        volume: 80,
    };

    let req_ok = req.clone();
    let adapter_ok = adapter.clone();
    let synth = tokio::task::spawn_blocking(move || adapter_ok.synthesize(&req_ok))
        .await
        .expect("join")
        .expect("real HTTP synthesis must succeed");
    assert!(synth.wav_path.is_file());
    assert_eq!(std::fs::read(&synth.wav_path).expect("read wav"), wav_bytes);

    // Invalid key returns recoverable error and NEVER leaks the secret key.
    let bad_adapter = CommercialTtsAdapter::new(
        CommercialTtsKind::ElevenLabs,
        CommercialTtsConfig {
            enabled: true,
            endpoint_url: format!("http://{addr}/tts"),
            api_key: Some("sk-secret-do-not-leak".to_owned()),
            region: None,
            voice_id: Some("voice-br".to_owned()),
            timeout_ms: 5_000,
        },
    )
    .with_output_dir(out_dir.path().to_path_buf())
    .with_local_test_transport();
    let err = tokio::task::spawn_blocking(move || bad_adapter.synthesize(&req))
        .await
        .expect("join")
        .expect_err("unauthorized must fail");
    assert!(!err.message.contains("sk-secret-do-not-leak"));

    server_handle.abort();
}

#[test]
fn commercial_tts_audio_normalizer_wraps_pcm_and_rejects_invalid_payloads() {
    use soundbot_server::domain::voice::tts_commercial::{
        CommercialTtsKind, normalize_remote_audio_to_wav,
    };

    // 1. Raw ElevenLabs pcm_22050 bytes -> valid 22050 Hz mono 16-bit RIFF/WAV
    let raw_pcm = vec![0x10u8; 640];
    let (wav, fmt) = normalize_remote_audio_to_wav(CommercialTtsKind::ElevenLabs, &raw_pcm)
        .expect("raw pcm_22050 must wrap to WAV");
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(wav.len(), 44 + 640);
    assert_eq!(fmt.sample_rate_hz, 22_050);
    assert_eq!(fmt.channels, 1);

    // 2. Raw Amazon Polly 16 kHz PCM -> valid 16000 Hz mono 16-bit RIFF/WAV
    let (polly_wav, polly_fmt) =
        normalize_remote_audio_to_wav(CommercialTtsKind::AmazonPolly, &raw_pcm)
            .expect("raw polly pcm must wrap to WAV");
    assert_eq!(&polly_wav[0..4], b"RIFF");
    assert_eq!(polly_fmt.sample_rate_hz, 16_000);

    // 3. Valid RIFF/WAV passed through verbatim
    let (pass_wav, pass_fmt) = normalize_remote_audio_to_wav(CommercialTtsKind::CustomRemote, &wav)
        .expect("valid wav passes through");
    assert_eq!(pass_wav, wav);
    assert_eq!(pass_fmt.sample_rate_hz, 22_050);

    // 4. JSON/HTML error bodies and compressed MP3 rejected explicitly
    let json_err = br#"{"detail":{"status":"quota_exceeded","message":"Not enough credits"}}"#;
    assert!(normalize_remote_audio_to_wav(CommercialTtsKind::ElevenLabs, json_err).is_err());

    let html_err = b"<html><body><h1>502 Bad Gateway</h1><p>Upstream error</p></body></html>";
    assert!(normalize_remote_audio_to_wav(CommercialTtsKind::ElevenLabs, html_err).is_err());

    let mut mp3_bytes = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
    mp3_bytes.resize(128, 0xAA);
    assert!(normalize_remote_audio_to_wav(CommercialTtsKind::ElevenLabs, &mp3_bytes).is_err());
}

#[test]
fn kws_handles_teamspeak_unk_noise_and_single_phrase_while_rejecting_casual_speech() {
    use soundbot_server::domain::voice::engine::ActivationPolicy;
    use soundbot_server::domain::voice::wake_word::evaluate_wake_word_text;

    // Isolated mode: allows exact wake word and at most 1 leading/trailing [unk] breath/mic-click.
    assert_eq!(
        evaluate_wake_word_text("pentelho", "Pentelho", ActivationPolicy::Isolated),
        (true, None)
    );
    assert_eq!(
        evaluate_wake_word_text("[unk] pentelho", "Pentelho", ActivationPolicy::Isolated),
        (true, None)
    );
    assert_eq!(
        evaluate_wake_word_text("pentelho [unk]", "Pentelho", ActivationPolicy::Isolated),
        (true, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "[unk] pentelho [unk]",
            "Pentelho",
            ActivationPolicy::Isolated
        ),
        (true, None)
    );
    // Isolated mode rejects multi-word sentences or wake word in the middle of speech.
    assert_eq!(
        evaluate_wake_word_text(
            "pentelho [unk] [unk]",
            "Pentelho",
            ActivationPolicy::Isolated
        ),
        (false, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "[unk] [unk] pentelho",
            "Pentelho",
            ActivationPolicy::Isolated
        ),
        (false, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "esse cara é pentelho",
            "Pentelho",
            ActivationPolicy::Isolated
        ),
        (false, None)
    );

    // SinglePhrase mode: allows optional 1 leading [unk] + wake word + trailing [unk] command speech.
    assert_eq!(
        evaluate_wake_word_text(
            "pentelho [unk] [unk] [unk]",
            "Pentelho",
            ActivationPolicy::SinglePhrase
        ),
        (true, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "[unk] pentelho [unk] [unk]",
            "Pentelho",
            ActivationPolicy::SinglePhrase
        ),
        (true, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "pentelho toca musica",
            "Pentelho",
            ActivationPolicy::SinglePhrase
        ),
        (true, Some("toca musica".to_owned()))
    );
    // SinglePhrase still rejects wake word embedded after multiple [unk] or real words.
    assert_eq!(
        evaluate_wake_word_text(
            "[unk] [unk] pentelho [unk]",
            "Pentelho",
            ActivationPolicy::SinglePhrase
        ),
        (false, None)
    );
    assert_eq!(
        evaluate_wake_word_text(
            "esse cara é pentelho",
            "Pentelho",
            ActivationPolicy::SinglePhrase
        ),
        (false, None)
    );
}

#[test]
fn stage10_native_voice_runtime_operates_with_zero_python_dependency() {
    use soundbot_server::domain::voice::bootstrap::resolve_piper_bin;
    use soundbot_server::domain::voice::engine::{
        ActivationPolicy, AudioFrame, AudioSource, ProviderLifecycleState, VadProvider,
        VoiceSessionOrchestrator, WakeWordDetector,
    };
    use soundbot_server::domain::voice::kws_native::NativeAcousticKwsDetector;
    use soundbot_server::domain::voice::vad::EarshotVadSegmenter;

    // 1. Native Piper binary resolution accepts explicit native path without requiring `.venv`.
    assert_eq!(
        resolve_piper_bin(Some("/opt/piper/piper")),
        "/opt/piper/piper"
    );

    // 2. Earshot VAD + Native Acoustic KWS + VoiceSessionOrchestrator run 100% in pure Rust.
    let mut vad = EarshotVadSegmenter::default();
    assert_eq!(vad.health().state, ProviderLifecycleState::Operational);

    let kws = NativeAcousticKwsDetector::with_templates(Vec::new());
    #[allow(clippy::cast_possible_truncation)]
    let ref_pcm: Vec<i16> = (0..9_600)
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 12_000.0) as i16
        })
        .collect();
    assert!(kws.enroll_pcm("pentelho_native", "Pentelho", &ref_pcm));
    assert_eq!(kws.health().state, ProviderLifecycleState::Operational);

    let src = AudioSource::TestFixture {
        label: "zero-python".to_owned(),
    };
    let t0 = Instant::now();
    let mut voiced_plus_silence = ref_pcm.clone();
    voiced_plus_silence.resize(voiced_plus_silence.len() + 12_000, 0);
    let _ = vad.push_frame(&AudioFrame::canonical_16k(
        src.clone(),
        t0,
        voiced_plus_silence,
    ));

    let det = kws
        .detect(&ref_pcm, "Pentelho", 0.75, ActivationPolicy::Isolated)
        .expect("native kws without python");
    assert!(det.detected);

    let mut orch = VoiceSessionOrchestrator::default();
    orch.on_wake_detected(
        src,
        uuid::Uuid::new_v4(),
        "whisper".to_owned(),
        ActivationPolicy::Isolated,
        true,
        t0,
    )
    .expect("session starts cleanly without python");
}
