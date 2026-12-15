use super::*;

#[tokio::test]
async fn voice_settings_default_disabled_enforce_admin_and_reject_non_vosk_providers() {
    let (state, _dir) = test_state();
    let user_hash = hash_password("userpass");
    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO users(username, password_hash, role) VALUES (?1, ?2, 'user')",
                rusqlite::params!["regular", user_hash],
            )?;
            Ok(())
        })
        .expect("insert regular user");

    let app = build_router(state);
    let admin_cookie = login_as(&app, "admin", "secret123").await;
    let user_cookie = login_as(&app, "regular", "userpass").await;

    // Non-admin user is forbidden on all /api/voice-triggers routes.
    let (status, _, _) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&user_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Defaults: disabled, Vosk offline, vosk-model-small-pt-0.3, restricted grammar.
    let (status, _, settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["enabled"], json!(false));
    assert_eq!(settings["recognitionMode"], json!("restricted"));
    assert_eq!(settings["sttProvider"], json!("vosk"));
    assert_eq!(settings["sttModel"], json!("vosk-model-small-pt-0.3"));
    assert_eq!(settings["ttsEnabled"], json!(false));

    let (status, _, voice_status) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/status",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(voice_status["state"], json!("disabled"));

    // Reject external cloud / LLM providers (only offline Vosk and Whisper are allowed).
    for forbidden_stt in ["openai", "llm", "google", "deepgram"] {
        let mut bad = settings.clone();
        bad["sttProvider"] = json!(forbidden_stt);
        let (status, _, _) = send_json(
            &app,
            Method::PATCH,
            "/api/voice-triggers/settings",
            Some(&admin_cookie),
            Some(bad),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // Providers endpoint returns real offline runtime probes (Vosk + Whisper + Piper + eSpeak NG, no cloud/OpenAI).
    let (status, _, providers) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/providers",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let arr = providers.as_array().expect("providers array");
    assert!(arr.iter().any(|p| p["id"] == "vosk"));
    assert!(arr.iter().any(|p| p["id"] == "whisper"));
    assert!(arr.iter().all(|p| p["id"] != "openai" && p["id"] != "llm"));
}

#[tokio::test]
async fn voice_triggers_crud_duplicate_and_validation() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    let (status, _, created) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers",
        Some(&cookie),
        Some(json!({
            "name": "Play Music",
            "description": "Pesquisa e toca música",
            "phrases": ["toca a música {query}"],
            "matchType": "pattern",
            "action": "music.play",
            "parameters": { "query": "{query}" },
            "priority": 100,
            "cooldownSeconds": 3,
            "minConfidence": 0.75,
            "requireWakeWord": true,
            "permissions": ["admin"],
            "responseTts": "Tocando {query}",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = created["id"].as_str().expect("id").to_owned();

    // Duplicate creates a disabled copy with "(cópia)" suffix.
    let (status, _, copy) = send_json(
        &app,
        Method::POST,
        &format!("/api/voice-triggers/{id}/duplicate"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(copy["name"], json!("Play Music (cópia)"));
    assert_eq!(copy["enabled"], json!(false));
    assert_ne!(copy["id"], json!(id));

    // Quick toggle PATCH { enabled: false }.
    let (status, _, toggled) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/voice-triggers/{id}"),
        Some(&cookie),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(toggled["enabled"], json!(false));

    // Invalid action parameter rejected.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers",
        Some(&cookie),
        Some(json!({
            "name": "Bad Sound",
            "phrases": ["som"],
            "matchType": "exact",
            "action": "sound.play",
            "parameters": {}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Delete works and subsequent delete returns 404.
    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/voice-triggers/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/voice-triggers/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn simulator_and_action_dispatcher_enforce_privacy_and_reuse_app_services() {
    let (state, _dir) = test_state();
    // Insert a sound into SoundboardRepository so `sound.play` dispatches into PlaybackManager.
    let sound_repo = SoundboardRepository::new(state.db.clone());
    let sound = sound_repo
        .insert_sound(&NewSound {
            name: "Buzina".to_owned(),
            original_filename: "buzina.wav".to_owned(),
            stored_filename: "buzina.wav".to_owned(),
            file_path: "buzina.wav".to_owned(),
            mime_type: "audio/wav".to_owned(),
            size_bytes: 1024,
            duration_ms: 500,
            volume: 80,
        })
        .expect("insert sound");

    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Enable voice recognition in settings.
    let (_, _, mut settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    settings["enabled"] = json!(true);
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Create pattern trigger + sound.play trigger + playback.volume trigger.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers",
        Some(&cookie),
        Some(json!({
            "name": "Tocar música",
            "phrases": ["toca a música {query}"],
            "matchType": "pattern",
            "action": "music.play",
            "parameters": { "query": "{query}" },
            "priority": 100,
            "cooldownSeconds": 0,
            "minConfidence": 0.75,
            "requireWakeWord": true,
            "permissions": ["admin"],
            "responseTts": "Tocando {query}",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers",
        Some(&cookie),
        Some(json!({
            "name": "Buzina",
            "phrases": ["toca a buzina"],
            "matchType": "exact",
            "action": "sound.play",
            "parameters": { "soundId": sound.id },
            "priority": 90,
            "cooldownSeconds": 0,
            "minConfidence": 0.7,
            "requireWakeWord": false,
            "permissions": ["todos"],
            "responseTts": "",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers",
        Some(&cookie),
        Some(json!({
            "name": "Ajustar Volume",
            "phrases": ["volume {volume}"],
            "matchType": "pattern",
            "action": "playback.volume",
            "parameters": { "volume": 50 },
            "priority": 80,
            "cooldownSeconds": 0,
            "minConfidence": 0.7,
            "requireWakeWord": false,
            "permissions": ["admin"],
            "responseTts": "",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Dry-run simulation extracts `{query}` and never stores raw speech in history.
    let (status, _, sim) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({
            "text": "Pentelho, toca a música Daft Punk secreto",
            "dryRun": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sim["recognized"], json!(true));
    assert_eq!(sim["phraseMatched"], json!("toca a música {query}"));
    assert_eq!(sim["parameters"]["query"], json!("daft punk secreto"));
    assert_eq!(sim["responseTts"], json!("Tocando daft punk secreto"));

    // Without wake word, `sound.play` MUST be rejected even if the trigger was created with requireWakeWord=false.
    let (status, _, no_wake) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "toca a buzina", "dryRun": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(no_wake["recognized"], json!(false));

    // Live dispatch (`dryRun: false`) for `sound.play` WITH wake word enqueues into PlaybackManager.
    let (status, _, live_sound) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "Pentelho, toca a buzina", "dryRun": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(live_sound["recognized"], json!(true));
    let queued = state
        .playback
        .queue_repo()
        .take_next_audio()
        .expect("queue");
    assert!(
        queued.is_some(),
        "sound.play must enqueue into PlaybackManager"
    );

    // Live dispatch (`dryRun: false`) for `playback.volume` WITH wake word updates PlaybackManager volume.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "Pentelho, volume 35", "dryRun": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state.playback.status().volume, 35);

    // Paginated history records raw `spokenText` for wake-word commands (so heard vs. executed
    // can be compared) while never storing `spokenText` for non-wake-word utterances.
    let (status, _, history) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/history?page=1&limit=10",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["meta"]["total"], json!(4));
    let entries = history["data"].as_array().expect("history data");
    assert!(
        entries.iter().any(|e| {
            e["spokenText"]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains("daft punk secreto"))
                && e["phraseMatched"] == "toca a música {query}"
        }),
        "wake-word command must record raw spokenText alongside matched phrase"
    );
    assert!(
        entries
            .iter()
            .filter(|e| e["status"] == "ignored")
            .all(|e| e.get("spokenText").is_none_or(Value::is_null)),
        "non-wake-word ignored utterances must never leak spokenText"
    );
}

#[tokio::test]
async fn stage13_and_14_voice_engine_migration_and_endpoints_work_without_teamspeak() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    // 1. Settings include new Stage 13 modular Voice Engine columns with safe defaults
    let (status, _, settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["vadProvider"], "earshot");
    assert_eq!(settings["activationPolicy"], "isolated");
    assert_eq!(settings["ttsFallbackEnabled"], true);
    assert_eq!(settings["maxConcurrentSessions"], 4);

    // 2. Patching modular engine settings persists cleanly without breaking existing fields
    let mut updated = settings.clone();
    updated["activationPolicy"] = json!("single_phrase");
    updated["ttsFallbackEnabled"] = json!(false);
    updated["maxConcurrentSessions"] = json!(8);
    let (status, _, saved) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(updated),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["activationPolicy"], "single_phrase");
    assert_eq!(saved["ttsFallbackEnabled"], false);
    assert_eq!(saved["maxConcurrentSessions"], 8);

    // 3. Engine providers endpoint works independently of TeamSpeak connection
    let (status, _, providers) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/engine/providers",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let arr = providers.as_array().expect("providers array");
    assert!(
        arr.iter()
            .any(|p| p["providerId"] == "earshot" && p["category"] == "vad")
    );
    assert!(
        arr.iter()
            .any(|p| p["providerId"] == "vosk_kws" && p["category"] == "kws")
    );
    assert!(
        arr.iter()
            .any(|p| p["providerId"] == "whisper" && p["category"] == "stt")
    );
    assert!(
        arr.iter()
            .any(|p| p["providerId"] == "piper" && p["category"] == "tts")
    );
    assert!(
        arr.iter()
            .any(|p| p["providerId"] == "elevenlabs" && p["state"] == "unavailable")
    );

    // 4. Engine sessions endpoint returns active sessions list
    let (status, _, sessions) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/engine/sessions",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(sessions.is_array());
}

#[tokio::test]
async fn stage14_standalone_stt_and_kws_upload_endpoints_validate_wav_and_work_without_teamspeak() {
    use base64::Engine as _;

    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    // 1. Corrupt WAV rejected with 400 Bad Request on both STT and KWS endpoints
    let bad_b64 = base64::engine::general_purpose::STANDARD.encode(b"not-a-valid-wav");
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/stt/transcribe",
        Some(&cookie),
        Some(json!({ "audioBase64": bad_b64, "provider": "whisper" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/kws/test",
        Some(&cookie),
        Some(json!({ "audioBase64": bad_b64 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 2. Valid silent 16 kHz mono WAV returns 200 OK with empty transcription on Whisper without TeamSpeak
    let num_samples = 1600u32;
    let data_bytes = num_samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);
    let good_b64 = base64::engine::general_purpose::STANDARD.encode(&wav);

    let (status, _, body) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/stt/transcribe",
        Some(&cookie),
        Some(json!({ "audioBase64": good_b64, "provider": "whisper" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["provider"], "whisper");
    assert_eq!(body["text"], "");
    assert_eq!(body["inputSampleRateHz"], 16_000);
    assert_eq!(body["durationMs"], 100);
}

#[tokio::test]
async fn stage14_provider_config_activation_redacts_api_key_and_updates_health() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    // 1. Enabling ElevenLabs without API key fails with 400
    let (status, _, _) = send_json(
        &app,
        Method::PUT,
        "/api/voice-triggers/engine/providers/tts/elevenlabs/config",
        Some(&cookie),
        Some(json!({ "enabled": true, "endpointUrl": "", "timeoutMs": 8000 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 2. Enabling Custom Remote with SSRF localhost URL fails with 400
    let (status, _, _) = send_json(
        &app,
        Method::PUT,
        "/api/voice-triggers/engine/providers/tts/custom_remote_tts/config",
        Some(&cookie),
        Some(json!({ "enabled": true, "endpointUrl": "https://127.0.0.1/tts", "timeoutMs": 8000 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 3. Enabling ElevenLabs with valid API key persists and never exposes raw key
    let (status, _, saved) = send_json(
        &app,
        Method::PUT,
        "/api/voice-triggers/engine/providers/tts/elevenlabs/config",
        Some(&cookie),
        Some(json!({
            "enabled": true,
            "endpointUrl": "https://api.elevenlabs.io/v1/text-to-speech",
            "apiKey": "sk-secret-test-key",
            "voiceId": "Rachel",
            "timeoutMs": 10000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["hasApiKey"], true);
    assert_eq!(saved["voiceId"], "Rachel");
    assert!(saved.get("apiKey").is_none());

    // 4. GET /engine/providers now reports ElevenLabs as `configured` (not `unavailable`)
    let (status, _, providers) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/engine/providers",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let arr = providers.as_array().expect("providers array");
    assert!(
        arr.iter()
            .any(|p| p["providerId"] == "elevenlabs" && p["state"] == "configured")
    );
}

#[tokio::test]
async fn stage9_live_model_manager_summary_and_safe_switch_rollback() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Seed a local Piper model file so storage summary reports real bytes > 0.
    let piper_dir = state.env.storage.data_root.join("models").join("piper");
    std::fs::create_dir_all(&piper_dir).expect("mkdir piper");
    std::fs::write(piper_dir.join("pt_BR-faber-medium.onnx"), vec![1u8; 4096]).expect("write onnx");
    std::fs::write(piper_dir.join("pt_BR-faber-medium.onnx.json"), b"{}").expect("write onnx json");

    // 1. GET /engine/models/summary returns live ModelManager disk accounting.
    let (status, _, summary) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/engine/models/summary",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(summary["totalBytes"].as_u64().unwrap_or(0) >= 4096);
    assert!(summary["installedCount"].as_u64().unwrap_or(0) >= 1);

    // 2. Switching to a corrupt/missing Whisper model fails validation and rolls back settings.
    let before = state.voice.repo().get_settings().expect("before");
    let (status, _, _err) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/models/switch",
        Some(&cookie),
        Some(json!({
            "category": "stt",
            "modelId": "ggml-tiny.bin"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let after = state.voice.repo().get_settings().expect("after");
    assert_eq!(after.stt_model, before.stt_model);

    // 3. Mere file existence never activates corrupt Piper artifacts.
    let (status, _, diagnostic) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/models/switch",
        Some(&cookie),
        Some(json!({
            "category": "tts",
            "modelId": "pt_BR-faber-medium"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(diagnostic.get("diagnostic").is_some());
    let final_settings = state.voice.repo().get_settings().expect("final");
    assert_eq!(final_settings.tts_model, before.tts_model);
    assert_eq!(final_settings.tts_provider, before.tts_provider);
}

#[tokio::test]
#[allow(clippy::too_many_lines, clippy::items_after_statements)]
async fn commercial_tts_settings_lab_wake_word_and_fallback_work_end_to_end() {
    use soundbot_server::domain::voice::engine::{
        AudioFormat, ProviderCapabilities, ProviderCategory, ProviderHealth,
        ProviderLifecycleState, SynthesisRequest, SynthesisResult, TtsProvider, VoiceError,
    };
    use soundbot_server::domain::voice::tts_commercial::wrap_pcm16_mono_as_wav;
    use std::sync::{Arc, Mutex};

    let (state, dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // 1. Selecting ElevenLabs BEFORE enabling it in Providers & Integrações is rejected (400).
    let (_, _, mut settings_json) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    settings_json["ttsEnabled"] = json!(true);
    settings_json["ttsProvider"] = json!("elevenlabs");
    settings_json["ttsModel"] = json!("eleven_flash_v2_5");
    settings_json["ttsVoice"] = json!("21m00Tcm4TlvDq8ikWAM");
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings_json.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 2. Enable & configure ElevenLabs via PUT /engine/providers/tts/elevenlabs/config.
    let (status, _, _) = send_json(
        &app,
        Method::PUT,
        "/api/voice-triggers/engine/providers/tts/elevenlabs/config",
        Some(&cookie),
        Some(json!({
            "enabled": true,
            "endpointUrl": "https://api.elevenlabs.io/v1/text-to-speech",
            "apiKey": "sk-test-elevenlabs-key",
            "voiceId": "21m00Tcm4TlvDq8ikWAM",
            "timeoutMs": 8000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 3. Now PATCH /api/voice-triggers/settings accepts elevenlabs + eleven_flash_v2_5 + Voice ID!
    let (status, _, saved) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings_json),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["ttsProvider"], "elevenlabs");
    assert_eq!(saved["ttsModel"], "eleven_flash_v2_5");
    assert_eq!(saved["ttsVoice"], "21m00Tcm4TlvDq8ikWAM");

    // 4. Register a test ElevenLabs TtsProvider capturing the exact SynthesisRequest.
    let seen_requests: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let wav_file = dir.path().join("elevenlabs-test.wav");
    let wav_bytes = wrap_pcm16_mono_as_wav(&vec![0u8; 640], 22_050);
    std::fs::write(&wav_file, &wav_bytes).expect("write wav");

    struct CaptureElevenLabs {
        seen: Arc<Mutex<Vec<(String, String, String)>>>,
        wav_path: std::path::PathBuf,
        fail: bool,
    }
    impl TtsProvider for CaptureElevenLabs {
        fn id(&self) -> &'static str {
            "elevenlabs"
        }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                streaming: true,
                offline: false,
                supports_custom_models: false,
                commercial_opt_in: true,
                languages: vec!["pt-BR".to_owned()],
                sample_rates_hz: vec![22_050],
            }
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: "elevenlabs".to_owned(),
                display_name: "ElevenLabs".to_owned(),
                category: ProviderCategory::Tts,
                state: ProviderLifecycleState::Configured,
                capabilities: self.capabilities(),
                latency_ms: Some(12),
                detail: None,
                last_error: None,
            }
        }
        fn synthesize(&self, req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
            self.seen.lock().expect("lock").push((
                req.text.clone(),
                req.model_id.clone(),
                req.voice.clone(),
            ));
            if self.fail {
                return Err(VoiceError::recoverable("elevenlabs", "simulated 503"));
            }
            Ok(SynthesisResult {
                provider_id: "elevenlabs".to_owned(),
                wav_path: self.wav_path.clone(),
                format: AudioFormat {
                    sample_rate_hz: 22_050,
                    channels: 1,
                    bits_per_sample: 16,
                },
                latency_ms: 12,
                cache_hit: false,
            })
        }
    }

    state
        .voice
        .provider_registry()
        .register_tts(Arc::new(CaptureElevenLabs {
            seen: seen_requests.clone(),
            wav_path: wav_file.clone(),
            fail: false,
        }));

    // 5. Test Lab (POST /engine/tts/synthesize) uses saved ElevenLabs provider + eleven_flash_v2_5!
    let (status, _, lab_res) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/tts/synthesize",
        Some(&cookie),
        Some(json!({ "text": "Como posso ajudar?" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lab_res["provider"], "elevenlabs");
    assert_eq!(lab_res["mimeType"], "audio/wav");

    // 6. Wake-word & spoken responses (synthesize_tts_with_fallback) also use ElevenLabs!
    let current_settings = state.voice.repo().get_settings().expect("settings");
    let synth = state
        .voice
        .synthesize_tts_with_fallback("Pausando a música.", &current_settings)
        .expect("wake/action tts via elevenlabs");
    assert_eq!(synth.wav_path, wav_file);

    let captured = seen_requests.lock().expect("lock").clone();
    assert_eq!(captured.len(), 2);
    assert_eq!(
        captured[0],
        (
            "Como posso ajudar?".to_owned(),
            "eleven_flash_v2_5".to_owned(),
            "21m00Tcm4TlvDq8ikWAM".to_owned()
        )
    );
    assert_eq!(
        captured[1],
        (
            "Pausando a música.".to_owned(),
            "eleven_flash_v2_5".to_owned(),
            "21m00Tcm4TlvDq8ikWAM".to_owned()
        )
    );

    // 7. When ElevenLabs fails and ttsFallbackEnabled = true, falls back cleanly to local Piper/eSpeak.
    struct DeterministicLocalFallback {
        provider_id: &'static str,
        wav_path: std::path::PathBuf,
    }
    impl TtsProvider for DeterministicLocalFallback {
        fn id(&self) -> &'static str {
            self.provider_id
        }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                offline: true,
                streaming: false,
                supports_custom_models: true,
                commercial_opt_in: false,
                languages: vec!["pt-BR".to_owned()],
                sample_rates_hz: vec![22_050],
            }
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: self.provider_id.to_owned(),
                display_name: "Deterministic Local Fallback".to_owned(),
                category: ProviderCategory::Tts,
                state: ProviderLifecycleState::Operational,
                capabilities: self.capabilities(),
                latency_ms: Some(1),
                detail: None,
                last_error: None,
            }
        }
        fn synthesize(&self, _req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
            Ok(SynthesisResult {
                provider_id: self.provider_id.to_owned(),
                wav_path: self.wav_path.clone(),
                format: AudioFormat {
                    sample_rate_hz: 22_050,
                    channels: 1,
                    bits_per_sample: 16,
                },
                latency_ms: 2,
                cache_hit: false,
            })
        }
    }
    state
        .voice
        .provider_registry()
        .register_tts(Arc::new(DeterministicLocalFallback {
            provider_id: "piper",
            wav_path: wav_file.clone(),
        }));
    state
        .voice
        .provider_registry()
        .register_tts(Arc::new(CaptureElevenLabs {
            seen: seen_requests,
            wav_path: wav_file,
            fail: true,
        }));
    let mut disabled_settings = current_settings.clone();
    disabled_settings.tts_fallback_enabled = false;
    let failure = state
        .voice
        .synthesize_tts_report("No fallback", &disabled_settings)
        .unwrap_err();
    let AppError::Voice(diagnostic) = failure else {
        panic!("expected voice diagnostic")
    };
    assert_eq!(diagnostic.provider, "elevenlabs");
    assert_eq!(diagnostic.model.as_deref(), Some("eleven_flash_v2_5"));
    let (_fb_res, fb_provider, original) = state
        .voice
        .synthesize_tts_report("Fallback local", &current_settings)
        .expect("fallback must succeed via MockTts piper/espeak");
    assert!(
        fb_provider == "piper" || fb_provider == "espeak-ng",
        "expected local fallback provider, got {fb_provider}"
    );
    assert_eq!(original.unwrap().provider, "elevenlabs");
    let (status, _, lab_fallback) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/tts/synthesize",
        Some(&cookie),
        Some(json!({"text":"fallback diagnostic"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lab_fallback["fallbackUsed"], true);
    assert_eq!(lab_fallback["diagnostic"]["provider"], "elevenlabs");
    let (status, _, template_fallback) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/tts/preview",
        Some(&cookie),
        Some(json!({"action":"music.pause", "template":"Pausando a música.", "speak":true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(template_fallback["diagnostic"]["provider"], "elevenlabs");
    assert!(template_fallback["fallbackProvider"].is_string());
}
