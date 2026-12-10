use super::*;

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stage2_whisper_models_catalog_and_active_model_deletion_protection() {
    let (state, dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    // 1. All 6 multilingual Whisper GGML models are present in the catalog.
    let (status, _, models) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let arr = models.as_array().expect("models array");
    for expected in [
        "ggml-tiny.bin",
        "ggml-tiny-q5_1.bin",
        "ggml-base.bin",
        "ggml-base-q5_1.bin",
        "ggml-small.bin",
        "ggml-small-q5_1.bin",
    ] {
        assert!(
            arr.iter()
                .any(|m| m["id"] == expected && m["provider"] == "whisper" && m["kind"] == "stt"),
            "missing Whisper catalog model {expected}"
        );
    }

    // 2. Place a valid GGML header file for ggml-base-q5_1.bin and select it in settings.
    let whisper_dir = dir.path().join("models").join("whisper");
    std::fs::create_dir_all(&whisper_dir).expect("mkdir whisper");
    let model_path = whisper_dir.join("ggml-base-q5_1.bin");
    let mut ggml_bytes = b"lmgg".to_vec();
    ggml_bytes.resize(2048, 0);
    std::fs::write(&model_path, &ggml_bytes).expect("write dummy ggml");

    let (_, _, mut settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    settings["sttProvider"] = json!("whisper");
    settings["sttModel"] = json!("ggml-base-q5_1.bin");
    settings["whisperThreads"] = json!(2);
    settings["language"] = json!("auto");
    let (status, _, saved) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["sttProvider"], json!("whisper"));
    assert_eq!(saved["sttModel"], json!("ggml-base-q5_1.bin"));
    assert_eq!(saved["whisperThreads"], json!(2));
    assert_eq!(saved["wakeWordProvider"], json!("vosk"));

    // 3. Model shows installed=true & active=true, and DELETE returns 409 Conflict.
    let (status, _, models_after) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let base_q5 = models_after
        .as_array()
        .expect("array")
        .iter()
        .find(|m| m["id"] == "ggml-base-q5_1.bin")
        .expect("ggml-base-q5_1.bin");
    assert_eq!(base_q5["installed"], json!(true));
    assert_eq!(base_q5["active"], json!(true));

    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        "/api/voice-triggers/models/whisper/ggml-base-q5_1.bin",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(model_path.exists(), "active model must not be deleted");

    // 4. Switch back to Vosk and verify deletion now succeeds.
    settings["sttProvider"] = json!("vosk");
    settings["sttModel"] = json!("vosk-model-small-pt-0.3");
    settings["language"] = json!("pt-BR");
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        "/api/voice-triggers/models/whisper/ggml-base-q5_1.bin",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!model_path.exists(), "inactive model should be removed");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stage2_multilingual_commands_and_wake_word_isolation() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Enable voice triggers with Whisper as Command STT and Vosk as Wake Word.
    let (_, _, mut settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    settings["enabled"] = json!(true);
    settings["sttProvider"] = json!("whisper");
    settings["sttModel"] = json!("ggml-base-q5_1.bin");
    settings["whisperThreads"] = json!(2);
    settings["language"] = json!("pt-BR");
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Invalid thread count (0 or 9) and unsupported wakeWordProvider are rejected.
    let mut bad_threads = settings.clone();
    bad_threads["whisperThreads"] = json!(0);
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(bad_threads),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let mut bad_wake = settings.clone();
    bad_wake["wakeWordProvider"] = json!("whisper");
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(bad_wake),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Multilingual music commands (PT + EN song/artist names) preserve arguments & Stage 1 confirmations.
    let cases = [
        (
            "Pentelho, toca a música Queen Bohemian Rhapsody",
            "queen bohemian rhapsody",
        ),
        ("Pentelho, toca a música Linkin Park", "linkin park"),
        (
            "Pentelho, toca a música The Sound of Silence",
            "the sound of silence",
        ),
        (
            "Pentelho, toca a música Bring Me to Life",
            "bring me to life",
        ),
    ];
    for (spoken, expected_query) in cases {
        let (status, _, sim) = send_json(
            &app,
            Method::POST,
            "/api/voice-triggers/simulate",
            Some(&cookie),
            Some(json!({ "text": spoken, "dryRun": true })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(sim["recognized"], json!(true), "failed on: {spoken}");
        assert_eq!(sim["parameters"]["query"], json!(expected_query));
        let tts = sim["responseTts"].as_str().unwrap_or_default();
        assert!(
            tts.to_lowercase().contains(expected_query),
            "expected confirmation to contain query '{expected_query}', got '{tts}'"
        );
    }

    // Passive audio without wake word must only invoke Wake Word (Vosk), never Whisper.
    let mock_vosk = Arc::new(MockVoskRecognizer::new("conversa normal do canal", 0.9));
    let svc = VoiceTriggerService::with_adapters(
        state.db.clone(),
        mock_vosk.clone(),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let speech_pcm = generate_speech_and_silence_pcm();
    let frame = VoicePcmFrame {
        speaker_id: 77,
        speaker_uid: Some("uid-77".to_owned()),
        speaker_name: Some("Alice".to_owned()),
        speaker_roles: vec!["admin".to_owned()],
        sample_rate: VOICE_SAMPLE_RATE_HZ,
        samples: speech_pcm,
    };
    let outcomes = svc
        .process_pcm_frame(&frame)
        .expect("process passive frame");
    assert!(
        matches!(
            outcomes.as_slice(),
            [LiveVoiceOutcome::Rejected(
                TriggerRejection::WakeWordMissing
            )]
        ),
        "passive speech without wake word should be rejected with WakeWordMissing without invoking Whisper, got {outcomes:?}"
    );
    assert!(
        !mock_vosk.restricted_calls.lock().expect("lock").is_empty(),
        "Vosk wake word recognizer should have been called"
    );
}

#[test]
fn stage2_whisper_missing_or_corrupt_model_and_silence_guard() {
    use soundbot_server::domain::voice::whisper::{
        WhisperRecognizer, WhisperTranscribeOptions, is_near_silence, is_valid_ggml_file,
        sanitize_whisper_transcript,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let recognizer = WhisperRecognizer::new(dir.path().to_path_buf());

    // Missing model returns clean error.
    let err = recognizer
        .transcribe_pcm(
            &[1000i16; 3200],
            &WhisperTranscribeOptions {
                model_id: "does-not-exist.bin".to_owned(),
                ..WhisperTranscribeOptions::default()
            },
        )
        .expect_err("missing model must error");
    assert!(err.to_string().contains("não encontrado"));

    // Corrupt non-GGML file is rejected by integrity check.
    let bad = dir.path().join("corrupt.bin");
    std::fs::write(&bad, vec![0u8; 2048]).expect("write corrupt");
    assert!(!is_valid_ggml_file(&bad));
    let err = recognizer
        .transcribe_pcm(
            &[1000i16; 3200],
            &WhisperTranscribeOptions {
                model_id: "corrupt.bin".to_owned(),
                ..WhisperTranscribeOptions::default()
            },
        )
        .expect_err("corrupt model must error");
    assert!(err.to_string().contains("inválido"));

    // Silence and spurious Whisper tokens are rejected.
    assert!(is_near_silence(&vec![0i16; 16_000]));
    assert_eq!(
        sanitize_whisper_transcript("[BLANK_AUDIO] (música) [silêncio]"),
        ""
    );
    assert_eq!(
        sanitize_whisper_transcript("  Toca   Bohemian Rhapsody! "),
        "Toca Bohemian Rhapsody!"
    );
}
