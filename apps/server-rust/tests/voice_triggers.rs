use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::auth::hash_password;
use soundbot_server::domain::voice::ports::{
    LocalTtsSynthesizer, RawTeamspeakVoicePacket, RecognitionHypothesis, SpeechRecognizer,
    TtsSynthesisRequest, TtsSynthesisResult, UnavailableAudioDecoder, VOICE_FRAME_SAMPLES_20MS,
    VOICE_SAMPLE_RATE_HZ, VoiceAudioDecoder, VoicePcmFrame, VoiceProvider,
};
use soundbot_server::domain::voice::service::{LiveVoiceOutcome, VoiceTriggerService};
use soundbot_server::domain::voice::trigger_engine::{TriggerRejection, normalize_text};
use soundbot_server::domain::voice::vad::WebRtcVadSegmenter;
use soundbot_server::domain::voice::vosk::{build_restricted_grammar, build_wake_word_grammar};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::soundboard::{NewSound, SoundboardRepository};
use soundbot_server::infrastructure::repositories::voice_triggers::{
    VoiceActionParameters, VoiceMatchType, VoiceRecognitionMode, VoiceTriggerInput,
};
use soundbot_server::shared::error::{AppError, AppResult};
use tower::ServiceExt;

fn test_state() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::new();
    vars.insert("NODE_ENV".to_owned(), "test".to_owned());
    vars.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    vars.insert("ADMIN_PASSWORD".to_owned(), "secret123".to_owned());
    vars.insert("JWT_SECRET".to_owned(), "jwt-secret-test".to_owned());
    vars.insert(
        "DATA_DIR".to_owned(),
        dir.path().to_string_lossy().into_owned(),
    );
    let env = Environment::from_map(&vars, dir.path()).expect("valid env");
    let db = Database::open_in_memory().expect("in-memory db");
    let state = AppState::new(env, db).expect("app state");
    (state, dir)
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        builder = builder.header(header::COOKIE, c);
    }
    let req = if let Some(json_body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json_body.to_string()))
            .expect("request")
    } else {
        builder.body(Body::empty()).expect("request")
    };

    let resp = app.clone().oneshot(req).await.expect("response");
    let status = resp.status();
    let set_cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).to_owned());
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, set_cookie, parsed)
}

async fn login_as(app: &axum::Router, username: &str, password: &str) -> String {
    let (status, cookie, _) = send_json(
        app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({ "username": username, "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookie.expect("session cookie")
}

/// Test-only mock `SpeechRecognizer` (never used in production) to deterministically test
/// restricted grammar, free mode, wake word, and trigger pipeline without requiring libvosk on CI.
struct MockVoskRecognizer {
    response_text: String,
    confidence: f64,
    restricted_calls: Mutex<Vec<Vec<String>>>,
    free_calls: Mutex<usize>,
}

impl MockVoskRecognizer {
    fn new(text: &str, confidence: f64) -> Self {
        Self {
            response_text: text.to_owned(),
            confidence,
            restricted_calls: Mutex::new(Vec::new()),
            free_calls: Mutex::new(0),
        }
    }
}

impl SpeechRecognizer for MockVoskRecognizer {
    fn recognize_restricted(
        &self,
        _pcm_16k_mono: &[i16],
        grammar: &[String],
    ) -> AppResult<RecognitionHypothesis> {
        self.restricted_calls
            .lock()
            .expect("lock")
            .push(grammar.to_vec());
        Ok(RecognitionHypothesis {
            text: self.response_text.clone(),
            confidence: self.confidence,
            latency_ms: 12,
        })
    }

    fn recognize_free(&self, _pcm_16k_mono: &[i16]) -> AppResult<RecognitionHypothesis> {
        *self.free_calls.lock().expect("lock") += 1;
        Ok(RecognitionHypothesis {
            text: self.response_text.clone(),
            confidence: self.confidence,
            latency_ms: 18,
        })
    }

    fn probe(&self) -> VoiceProvider {
        VoiceProvider {
            id: "vosk".to_owned(),
            name: "Vosk Mock (Test Only)".to_owned(),
            kind: "stt".to_owned(),
            available: true,
            latency_ms: Some(10),
            error: None,
        }
    }
}

struct MockTts;
impl LocalTtsSynthesizer for MockTts {
    fn synthesize(&self, _req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        Err(AppError::service_unavailable("mock tts"))
    }
    fn probe_providers(&self) -> Vec<VoiceProvider> {
        Vec::new()
    }
}

struct MockReadyDecoder;
impl VoiceAudioDecoder for MockReadyDecoder {
    fn decode_to_16k_mono(&self, _packet: &RawTeamspeakVoicePacket) -> AppResult<Option<Vec<i16>>> {
        Ok(None)
    }
    fn is_available(&self) -> bool {
        true
    }
    fn unavailable_reason(&self) -> Option<String> {
        None
    }
}

/// Generates a synthetic speech-like 16 kHz PCM signal (multi-harmonic formant burst)
/// followed by silence so WebRTC VAD detects speech onset and utterance completion.
fn generate_speech_and_silence_pcm() -> Vec<i16> {
    let speech_frames = 35usize; // 700 ms of speech-like vocal formants
    let silence_frames = 60usize; // 1200 ms trailing silence
    let mut samples =
        Vec::with_capacity((speech_frames + silence_frames) * VOICE_FRAME_SAMPLES_20MS);

    let speech_samples = speech_frames * VOICE_FRAME_SAMPLES_20MS;
    let mut phase_f0 = 0.0f64;
    for i in 0..speech_samples {
        let i_u32 = u32::try_from(i).expect("fits u32");
        let t = f64::from(i_u32) / f64::from(VOICE_SAMPLE_RATE_HZ);
        let env = (0.5 + 0.5 * (2.0 * PI * 3.5 * t).sin()).powf(0.6);
        let f0 = 140.0 + 15.0 * (2.0 * PI * 1.2 * t).sin();
        phase_f0 += 2.0 * PI * f0 / f64::from(VOICE_SAMPLE_RATE_HZ);
        let mut sig = 0.0f64;
        for h in 1..=14 {
            let hf = f0 * f64::from(h);
            let f1 = (-((hf - 650.0) / 180.0).powi(2)).exp();
            let f2 = 0.7 * (-((hf - 1450.0) / 260.0).powi(2)).exp();
            let f3 = 0.35 * (-((hf - 2550.0) / 320.0).powi(2)).exp();
            sig += (0.15 + f1 + f2 + f3) * (phase_f0 * f64::from(h)).sin();
        }
        let scaled = (sig * env * 2200.0).clamp(-28000.0, 28000.0);
        #[allow(clippy::cast_possible_truncation)]
        samples.push(scaled.round() as i16);
    }
    samples.resize(
        (speech_frames + silence_frames) * VOICE_FRAME_SAMPLES_20MS,
        0,
    );
    samples
}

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

#[test]
fn webrtc_vad_vosk_grammar_wake_word_and_honest_status_work_end_to_end() {
    // 1. WebRTC VAD ignores pure silence and segments speech + trailing silence.
    let mut vad = WebRtcVadSegmenter::default();
    let silence = vec![0i16; VOICE_FRAME_SAMPLES_20MS * 10];
    assert_eq!(vad.push_pcm(&silence).len(), 0);

    let speech_pcm = generate_speech_and_silence_pcm();
    let segments = vad.push_pcm(&speech_pcm);
    assert_eq!(segments.len(), 1, "WebRTC VAD must emit 1 speech segment");

    // 2. Grammar builder produces compact restricted grammar with wake word + triggers + [unk].
    let db = Database::open_in_memory().expect("db");
    let recognizer = Arc::new(MockVoskRecognizer::new("pentelho silencio total", 0.92));
    let service_degraded = VoiceTriggerService::with_adapters(
        db.clone(),
        recognizer.clone(),
        Arc::new(MockTts),
        Arc::new(UnavailableAudioDecoder),
    );

    let mut cfg = service_degraded.repo().get_settings().expect("settings");
    cfg.enabled = true;
    service_degraded.repo().save_settings(&cfg).expect("save");

    // Honest status: even with Vosk available, UnavailableAudioDecoder MUST report `degraded`, never `listening`.
    let st = service_degraded.status(true).expect("status");
    assert_eq!(st.state, "degraded");

    let trigger = service_degraded
        .repo()
        .create_trigger(&VoiceTriggerInput {
            name: "Silencio Total".to_owned(),
            description: String::new(),
            phrases: vec!["silêncio total".to_owned()],
            match_type: VoiceMatchType::Contains,
            action: "music.pause".to_owned(),
            parameters: VoiceActionParameters::default(),
            priority: 100,
            cooldown_seconds: 30,
            min_confidence: 0.75,
            require_wake_word: true,
            permissions: vec!["admin".to_owned()],
            response_tts: String::new(),
            enabled: true,
        })
        .expect("create trigger");

    let grammar = build_restricted_grammar(&cfg.wake_word, &[trigger]);
    assert!(grammar.contains(&normalize_text("Pentelho")));
    assert!(grammar.contains(&"silencio total".to_owned()));
    assert_eq!(grammar.last().map(String::as_str), Some("[unk]"));
    assert_eq!(
        build_wake_word_grammar("Pentelho"),
        vec!["pentelho".to_owned(), "[unk]".to_owned()]
    );

    // 3. Full PCM pipeline with restricted grammar default -> wake word + command match + cooldown!
    let service_ready = VoiceTriggerService::with_adapters(
        db,
        recognizer.clone(),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    assert_eq!(
        service_ready.status(true).expect("status").state,
        "listening"
    );

    let frame = VoicePcmFrame {
        speaker_id: 7,
        speaker_uid: Some("uid-7".to_owned()),
        speaker_name: Some("Leonardo".to_owned()),
        speaker_roles: vec!["admin".to_owned()],
        sample_rate: VOICE_SAMPLE_RATE_HZ,
        samples: speech_pcm.clone(),
    };
    let outcomes = service_ready.process_pcm_frame(&frame).expect("process");
    assert!(
        matches!(
            outcomes.as_slice(),
            [LiveVoiceOutcome::WakeWordDetected { .. }, LiveVoiceOutcome::Matched(m)]
                if m.trigger.action == "music.pause"
        ),
        "expected WakeWordDetected then matched music.pause, got {outcomes:?}"
    );
    assert!(
        recognizer.restricted_calls.lock().expect("lock").len() >= 2,
        "restricted mode must call Vosk restricted grammar for wake word and command"
    );
    assert_eq!(*recognizer.free_calls.lock().expect("lock"), 0);

    // Immediate repeat hits cooldown.
    let outcomes2 = service_ready.process_pcm_frame(&frame).expect("process 2");
    assert!(matches!(
        outcomes2.as_slice(),
        [LiveVoiceOutcome::Rejected(
            TriggerRejection::CooldownActive { .. }
        )]
    ));

    // Switch to optional free recognition mode -> invokes `recognize_free`.
    cfg.recognition_mode = VoiceRecognitionMode::Free;
    service_ready.repo().save_settings(&cfg).expect("save free");
    let _ = service_ready
        .process_pcm_frame(&frame)
        .expect("process free");
    assert_eq!(*recognizer.free_calls.lock().expect("lock"), 1);
}

#[tokio::test]
async fn streamforge_voice_audio_decoder_decodes_real_teamspeak_opus_packets_to_16khz_pcm() {
    use soundbot_server::domain::voice::streamforge_adapter::{
        StreamforgeVoiceAudioDecoder, TS_CODEC_OPUS_VOICE,
    };
    use streamforge_rs::core::CancellationToken;
    use streamforge_rs::ffmpeg::{
        Config as FfmpegConfig, Ffmpeg, opus_stream::Config as OpusStreamConfig,
        pcm_convert::RawPcmInputConfig,
    };

    let ffmpeg = Ffmpeg::new(FfmpegConfig::default()).expect("ffmpeg");
    let cancel = CancellationToken::new();

    // Synthesize 200 ms of 48 kHz mono 440 Hz audio and encode to real Opus packets.
    let mut pcm48 = Vec::with_capacity(9_600 * 2);
    for i in 0..9_600u32 {
        let t = f64::from(i) / 48_000.0;
        #[allow(clippy::cast_possible_truncation)]
        let sample = ((2.0 * PI * 440.0 * t).sin() * 18_000.0).round() as i16;
        pcm48.extend_from_slice(&sample.to_le_bytes());
    }

    let opus_packets = ffmpeg
        .encode_raw_pcm_to_opus(
            &pcm48,
            RawPcmInputConfig {
                sample_rate: 48_000,
                channels: 1,
                ..Default::default()
            },
            OpusStreamConfig {
                channels: 1,
                ..Default::default()
            },
            &cancel,
        )
        .await
        .expect("encode opus");
    assert_ne!(opus_packets.len(), 0);

    let decoder = StreamforgeVoiceAudioDecoder::new();
    assert!(decoder.is_available());

    let mut decoded_samples = Vec::new();
    for opus_payload in opus_packets {
        let pkt = RawTeamspeakVoicePacket {
            client_id: 42,
            codec: TS_CODEC_OPUS_VOICE,
            opus_payload,
        };
        if let Some(chunk) = decoder.ingest_packet(&pkt).await.expect("ingest") {
            decoded_samples.extend(chunk);
        }
    }
    // Send TeamSpeak end-of-speech marker (empty Opus payload) to flush remaining packets.
    if let Some(tail) = decoder
        .ingest_packet(&RawTeamspeakVoicePacket {
            client_id: 42,
            codec: TS_CODEC_OPUS_VOICE,
            opus_payload: Vec::new(),
        })
        .await
        .expect("flush")
    {
        decoded_samples.extend(tail);
    }

    assert!(
        decoded_samples.len() >= 2_400,
        "expected ~3200 samples at 16 kHz mono, got {}",
        decoded_samples.len()
    );
    let peak = decoded_samples
        .iter()
        .map(|s| s.unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(
        peak > 1_000,
        "decoded 16 kHz PCM must preserve audio energy"
    );
}

#[tokio::test]
async fn fresh_database_seeds_all_supported_voice_trigger_actions() {
    use soundbot_server::domain::voice::actions::{ActionRegistry, SUPPORTED_VOICE_ACTIONS};

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    let (status, _, triggers_json) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let triggers = state.voice.repo().list_triggers().expect("list triggers");
    assert_eq!(
        triggers_json.as_array().map(Vec::len),
        Some(SUPPORTED_VOICE_ACTIONS.len())
    );

    // Every supported action must have a seeded trigger that passes ActionRegistry validation.
    for action in SUPPORTED_VOICE_ACTIONS {
        let seeded = triggers
            .iter()
            .find(|t| t.action == *action)
            .unwrap_or_else(|| panic!("missing seeded voice trigger for action '{action}'"));
        let as_input = VoiceTriggerInput {
            name: seeded.name.clone(),
            description: seeded.description.clone(),
            phrases: seeded.phrases.clone(),
            match_type: seeded.match_type,
            action: seeded.action.clone(),
            parameters: seeded.parameters.clone(),
            priority: seeded.priority,
            cooldown_seconds: seeded.cooldown_seconds,
            min_confidence: seeded.min_confidence,
            require_wake_word: seeded.require_wake_word,
            permissions: seeded.permissions.clone(),
            response_tts: seeded.response_tts.clone(),
            enabled: seeded.enabled,
        };
        ActionRegistry::validate_trigger_input(&as_input)
            .unwrap_or_else(|err| panic!("seeded trigger '{action}' invalid: {err}"));

        // Server-specific triggers start disabled; generic actions start enabled.
        if matches!(*action, "sound.play" | "bot.move") {
            assert!(!seeded.enabled, "'{action}' seed should start disabled");
        } else {
            assert!(seeded.enabled, "'{action}' seed should start enabled");
        }
    }
}

#[tokio::test]
async fn restricted_mode_falls_back_to_free_for_pattern_query_and_flushes_on_end_of_speech() {
    struct PatternFallbackMockRecognizer;

    impl SpeechRecognizer for PatternFallbackMockRecognizer {
        fn recognize_restricted(
            &self,
            _pcm_16k_mono: &[i16],
            grammar: &[String],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            // Wake-word pass has only [wake_word, "[unk]"]; command pass has full trigger grammar.
            let text = if grammar.len() <= 2 {
                "pentelho".to_owned()
            } else {
                "pentelho toca a musica [unk]".to_owned()
            };
            Ok(RecognitionHypothesis {
                text,
                confidence: 0.91,
                latency_ms: 8,
            })
        }

        fn recognize_free(
            &self,
            _pcm_16k_mono: &[i16],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: "pentelho toca a musica daft punk".to_owned(),
                confidence: 0.89,
                latency_ms: 14,
            })
        }

        fn probe(&self) -> VoiceProvider {
            VoiceProvider {
                id: "vosk".to_owned(),
                name: "Vosk Mock".to_owned(),
                kind: "stt".to_owned(),
                available: true,
                latency_ms: Some(8),
                error: None,
            }
        }
    }

    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(PatternFallbackMockRecognizer),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let mut settings = svc.repo().get_settings().expect("settings");
    settings.enabled = true;
    svc.repo().save_settings(&settings).expect("save settings");

    // Feed speech PCM WITHOUT trailing silence (simulating TeamSpeak stopping UDP packets on release).
    #[allow(clippy::cast_possible_truncation)]
    let speech_pcm: Vec<i16> = (0..(320 * 20))
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            (f64::sin(2.0 * std::f64::consts::PI * 300.0 * t) * 14_000.0) as i16
        })
        .collect();
    let buffering = svc
        .process_pcm_frame(&VoicePcmFrame {
            speaker_id: 7,
            speaker_uid: Some("uid-7".to_owned()),
            speaker_name: Some("Pacheco".to_owned()),
            speaker_roles: vec!["todos".to_owned()],
            sample_rate: 16_000,
            samples: speech_pcm,
        })
        .expect("process_pcm_frame");
    assert_eq!(buffering, vec![LiveVoiceOutcome::Buffering]);

    // End-of-speech marker flushes the speaker's VAD buffer and triggers restricted -> free fallback.
    let flushed = svc
        .flush_speaker_utterance(
            7,
            Some("uid-7".to_owned()),
            Some("Pacheco".to_owned()),
            vec!["todos".to_owned()],
        )
        .expect("flush_speaker_utterance");

    // Wake word + command emits WakeWordDetected first (for "Como posso ajudar?"), then Matched.
    assert!(
        matches!(
            flushed.first(),
            Some(LiveVoiceOutcome::WakeWordDetected { .. })
        ),
        "expected WakeWordDetected before Matched, got {flushed:?}"
    );
    let matched = flushed
        .into_iter()
        .find_map(|o| match o {
            LiveVoiceOutcome::Matched(m) => Some(m),
            _ => None,
        })
        .expect("expected music.play trigger match after end-of-speech flush");

    assert_eq!(matched.trigger.action, "music.play");
    assert_eq!(matched.parameters.query.as_deref(), Some("daft punk"));
}

#[tokio::test]
async fn empty_utterances_are_never_persisted_in_voice_or_unified_history() {
    struct EmptyMockRecognizer;

    impl SpeechRecognizer for EmptyMockRecognizer {
        fn recognize_restricted(
            &self,
            _pcm_16k_mono: &[i16],
            _grammar: &[String],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: String::new(),
                confidence: 0.0,
                latency_ms: 4,
            })
        }

        fn recognize_free(
            &self,
            _pcm_16k_mono: &[i16],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: String::new(),
                confidence: 0.0,
                latency_ms: 4,
            })
        }

        fn probe(&self) -> VoiceProvider {
            VoiceProvider {
                id: "vosk".to_owned(),
                name: "Vosk Empty Mock".to_owned(),
                kind: "stt".to_owned(),
                available: true,
                latency_ms: Some(4),
                error: None,
            }
        }
    }

    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db.clone(),
        Arc::new(EmptyMockRecognizer),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let mut settings = svc.repo().get_settings().expect("settings");
    settings.enabled = true;
    svc.repo().save_settings(&settings).expect("save settings");

    #[allow(clippy::cast_possible_truncation)]
    let speech_pcm: Vec<i16> = (0..(320 * 20))
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            (f64::sin(2.0 * std::f64::consts::PI * 300.0 * t) * 14_000.0) as i16
        })
        .collect();
    let _ = svc
        .process_pcm_frame(&VoicePcmFrame {
            speaker_id: 9,
            speaker_uid: None,
            speaker_name: None,
            speaker_roles: vec!["todos".to_owned()],
            sample_rate: 16_000,
            samples: speech_pcm,
        })
        .expect("process_pcm_frame");

    let outcomes = svc
        .flush_speaker_utterance(9, None, None, vec!["todos".to_owned()])
        .expect("flush");
    assert_eq!(
        outcomes,
        vec![LiveVoiceOutcome::Rejected(
            TriggerRejection::WakeWordMissing
        )]
    );

    let unified_hist_count: i64 = db
        .with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM history WHERE category = 'voice'",
                [],
                |r| r.get(0),
            )
        })
        .expect("count unified voice history");

    assert_eq!(
        unified_hist_count, 0,
        "fala_vazia must not be inserted into unified history"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn unrecognized_command_after_wake_word_emits_configurable_fallback_and_models_endpoint_works()
 {
    struct UnrecognizedMockRecognizer;

    impl SpeechRecognizer for UnrecognizedMockRecognizer {
        fn recognize_restricted(
            &self,
            _pcm_16k_mono: &[i16],
            grammar: &[String],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            let text = if grammar.len() <= 2 {
                "pentelho".to_owned()
            } else {
                "pentelho comando inexistente".to_owned()
            };
            Ok(RecognitionHypothesis {
                text,
                confidence: 0.90,
                latency_ms: 5,
            })
        }

        fn recognize_free(
            &self,
            _pcm_16k_mono: &[i16],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: "pentelho comando inexistente".to_owned(),
                confidence: 0.90,
                latency_ms: 5,
            })
        }

        fn probe(&self) -> VoiceProvider {
            VoiceProvider {
                id: "vosk".to_owned(),
                name: "Vosk Unrecognized Mock".to_owned(),
                kind: "stt".to_owned(),
                available: true,
                latency_ms: Some(5),
                error: None,
            }
        }
    }

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Default unrecognizedResponseTts is "não entendi".
    let (status, _, settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["unrecognizedResponseTts"], json!("não entendi"));

    // GET /api/voice-triggers/models lists curated Vosk, Piper, and eSpeak NG models.
    let (status, _, models_json) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let models = models_json.as_array().expect("models array");
    assert!(
        models
            .iter()
            .any(|m| m["provider"] == "vosk" && m["id"] == "vosk-model-small-pt-0.3")
    );
    assert!(
        models
            .iter()
            .any(|m| m["provider"] == "piper" && m["id"] == "pt_BR-faber-medium")
    );

    // Unrecognized command after wake word emits SpeakFallback with configured phrase.
    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(UnrecognizedMockRecognizer),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let mut cfg = svc.repo().get_settings().expect("settings");
    cfg.enabled = true;
    svc.repo().save_settings(&cfg).expect("save");

    #[allow(clippy::cast_possible_truncation)]
    let speech_pcm: Vec<i16> = (0..(320 * 20))
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            (f64::sin(2.0 * std::f64::consts::PI * 300.0 * t) * 14_000.0) as i16
        })
        .collect();
    let _ = svc
        .process_pcm_frame(&VoicePcmFrame {
            speaker_id: 11,
            speaker_uid: None,
            speaker_name: None,
            speaker_roles: vec!["todos".to_owned()],
            sample_rate: 16_000,
            samples: speech_pcm,
        })
        .expect("process");
    let outcomes = svc
        .flush_speaker_utterance(11, None, None, vec!["todos".to_owned()])
        .expect("flush");
    assert!(
        outcomes.iter().any(|o| matches!(
            o,
            LiveVoiceOutcome::SpeakFallback { text } if text == "não entendi"
        )),
        "expected SpeakFallback('não entendi'), got {outcomes:?}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stage1_all_11_seeded_templates_and_migration_015_preserve_user_customizations() {
    use soundbot_server::domain::voice::templates::default_template_for_action;

    let (state, _dir) = test_state();
    let triggers = state.voice.repo().list_triggers().expect("list triggers");
    assert_eq!(triggers.len(), 11);

    for trigger in &triggers {
        let expected = default_template_for_action(&trigger.action);
        assert_eq!(
            trigger.response_tts, expected,
            "seeded trigger '{}' ({}) must have canonical Stage 1 confirmation template",
            trigger.id, trigger.action
        );
        if matches!(trigger.action.as_str(), "sound.play" | "bot.move") {
            assert!(
                !trigger.enabled,
                "example trigger '{}' must stay disabled after migration 015",
                trigger.id
            );
        }
    }

    // Verify consolidated 001_initial.sql baseline preserves user-customized response_tts on re-application.
    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE voice_triggers SET response_tts = 'Minha resposta customizada {query}' \
                 WHERE id = 'seed-voice-music-play'",
                [],
            )?;
            conn.execute_batch(include_str!("../migrations/001_initial.sql"))?;
            Ok(())
        })
        .expect("re-apply consolidated baseline");

    let after = state
        .voice
        .repo()
        .list_triggers()
        .expect("list after")
        .into_iter()
        .find(|t| t.id == "seed-voice-music-play")
        .expect("seed-voice-music-play");
    assert_eq!(after.response_tts, "Minha resposta customizada {query}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stage1_prepare_resolves_providers_dynamic_volume_sound_and_real_track_history() {
    use soundbot_server::domain::voice::actions::{ActionDispatcher, spoken_error_for_action};
    use soundbot_server::infrastructure::repositories::music::{MusicRepository, NewMusicTrack};

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Seed tracks across YouTube, YouTube Music, and Spotify in local cache.
    let music_repo = MusicRepository::new(state.db.clone());
    music_repo
        .save_track(&NewMusicTrack {
            provider: "youtube_music".to_owned(),
            provider_id: "ytm-queen-1".to_owned(),
            title: "Bohemian Rhapsody (Remastered)".to_owned(),
            artist: Some("Queen".to_owned()),
            album: None,
            duration_ms: Some(354_000),
            thumbnail: None,
            url: "https://music.youtube.com/watch?v=fJ9rUzIMcZQ".to_owned(),
            playable: true,
        })
        .expect("save ytm track");
    music_repo
        .save_track(&NewMusicTrack {
            provider: "youtube".to_owned(),
            provider_id: "yt-daft-1".to_owned(),
            title: "Daft Punk - Get Lucky".to_owned(),
            artist: Some("Daft Punk".to_owned()),
            album: None,
            duration_ms: Some(248_000),
            thumbnail: None,
            url: "https://www.youtube.com/watch?v=5NV6Rdv1a3I".to_owned(),
            playable: true,
        })
        .expect("save yt track");

    // 1. YouTube Music enabled -> announces "YouTube Music" and records real track title in history phrase.
    let voice_settings = state.voice.repo().get_settings().expect("voice settings");
    let prepared_ytm = ActionDispatcher::prepare(
        &state,
        "music.play",
        &VoiceActionParameters {
            query: Some("Queen Bohemian Rhapsody".to_owned()),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        Some("Leonardo".to_owned()),
    )
    .await
    .expect("prepare ytm");
    assert_eq!(
        prepared_ytm.render_confirmation("Tocando no {provider} a música {query}."),
        Some("Tocando no YouTube Music a música Queen Bohemian Rhapsody.".to_owned())
    );
    assert_eq!(
        prepared_ytm.history_phrase("tocar música {query}"),
        "tocar música Bohemian Rhapsody (Remastered)"
    );

    // 2. YouTube track resolved when query matches YouTube track -> announces "YouTube".
    let prepared_yt = ActionDispatcher::prepare(
        &state,
        "music.play",
        &VoiceActionParameters {
            query: Some("Daft Punk".to_owned()),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        Some("Leonardo".to_owned()),
    )
    .await
    .expect("prepare yt");
    assert_eq!(
        prepared_yt.render_confirmation("Tocando no {provider} a música {query}."),
        Some("Tocando no YouTube a música Daft Punk.".to_owned())
    );
    assert_eq!(
        prepared_yt.history_phrase("tocar música {query}"),
        "tocar música Daft Punk - Get Lucky"
    );

    // 3. Disabled music providers -> explicit error without enabling disabled providers.
    let mut app_cfg = state.settings.application();
    app_cfg.youtube_enabled = false;
    app_cfg.youtube_music_enabled = false;
    app_cfg.spotify_enabled = false;
    state
        .settings
        .update_application(app_cfg)
        .expect("disable providers");
    let err = ActionDispatcher::prepare(
        &state,
        "music.play",
        &VoiceActionParameters {
            query: Some("Queen".to_owned()),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        None,
    )
    .await
    .expect_err("must fail when all music providers are disabled");
    assert_eq!(
        spoken_error_for_action("music.play", &err),
        "Não consegui reproduzir a música."
    );

    // 4. Dynamic volume (both digits and Portuguese words) overrides fixed seed fallback 50.
    let mut settings = state.voice.repo().get_settings().expect("settings");
    settings.enabled = true;
    state.voice.repo().save_settings(&settings).expect("save");
    let sim_digits = state
        .voice
        .simulate_text(
            "Pentelho, coloca o volume em 35",
            true,
            vec!["todos".to_owned()],
        )
        .expect("sim digits");
    assert!(sim_digits.recognized);
    assert_eq!(sim_digits.parameters.volume, Some(35));

    let sim_words = state
        .voice
        .simulate_text(
            "Pentelho, coloca o volume em trinta e cinco",
            true,
            vec!["todos".to_owned()],
        )
        .expect("sim words");
    assert!(sim_words.recognized);
    assert_eq!(sim_words.parameters.volume, Some(35));

    let prepared_vol = ActionDispatcher::prepare(
        &state,
        "playback.volume",
        &sim_words.parameters,
        &voice_settings,
        "uid-1",
        None,
    )
    .await
    .expect("prepare volume");
    assert_eq!(
        prepared_vol.render_confirmation("Ajustando o volume para {volume} por cento."),
        Some("Ajustando o volume para 35 por cento.".to_owned())
    );
    ActionDispatcher::execute(&state, &prepared_vol, &voice_settings)
        .await
        .expect("execute volume");
    assert_eq!(state.playback.status().volume, 35);

    // 5. Soundboard name resolution.
    let sound = SoundboardRepository::new(state.db.clone())
        .insert_sound(&NewSound {
            name: "Buzina".to_owned(),
            original_filename: "buzina.wav".to_owned(),
            stored_filename: "buzina.wav".to_owned(),
            file_path: "buzina.wav".to_owned(),
            mime_type: "audio/wav".to_owned(),
            size_bytes: 512,
            duration_ms: 400,
            volume: 80,
        })
        .expect("insert sound");
    let prepared_sound = ActionDispatcher::prepare(
        &state,
        "sound.play",
        &VoiceActionParameters {
            sound_id: Some(sound.id),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        None,
    )
    .await
    .expect("prepare sound");
    assert_eq!(
        prepared_sound.render_confirmation("Reproduzindo o som {soundName}."),
        Some("Reproduzindo o som Buzina.".to_owned())
    );

    // 6. Templates metadata and TTS preview HTTP endpoints.
    let (status, _, specs) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/templates",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(specs.as_array().map(Vec::len), Some(11));

    let (status, _, preview) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/tts/preview",
        Some(&cookie),
        Some(json!({
            "action": "music.play",
            "template": "Tocando no {provider} a música {query}.",
            "speak": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        preview["renderedText"],
        json!("Tocando no YouTube Music a música Queen Bohemian Rhapsody.")
    );
    assert_eq!(preview["spoken"], json!(false));
}

#[tokio::test]
async fn stage1_strict_tts_before_action_ordering_and_tts_failure_fallback() {
    use soundbot_server::domain::voice::service::run_confirmed_action;
    use soundbot_server::shared::error::AppError;

    // 1. TTS must finish completely BEFORE action starts.
    let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_speak = Arc::clone(&events);
    let ev_exec = Arc::clone(&events);

    let out = run_confirmed_action(
        Some("Pausando a música."),
        move |_text| {
            let ev = Arc::clone(&ev_speak);
            async move {
                ev.lock().expect("lock").push("tts_start");
                tokio::task::yield_now().await;
                ev.lock().expect("lock").push("tts_end");
                Ok(())
            }
        },
        move || {
            let ev = Arc::clone(&ev_exec);
            async move {
                ev.lock().expect("lock").push("action_start");
                ev.lock().expect("lock").push("action_end");
                Ok("ok")
            }
        },
    )
    .await
    .expect("run_confirmed_action");
    assert_eq!(out, "ok");
    assert_eq!(
        *events.lock().expect("lock"),
        vec!["tts_start", "tts_end", "action_start", "action_end"]
    );

    // 2. When TTS fails, fallback policy still executes the action exactly once.
    let exec_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let exec_count_c = Arc::clone(&exec_count);
    let res = run_confirmed_action(
        Some("Pausando a música."),
        |_| async { Err(AppError::service_unavailable("tts offline")) },
        move || {
            let c = Arc::clone(&exec_count_c);
            async move {
                c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("executed_despite_tts_error")
            }
        },
    )
    .await
    .expect("fallback execution");
    assert_eq!(res, "executed_despite_tts_error");
    assert_eq!(exec_count.load(std::sync::atomic::Ordering::SeqCst), 1);

    // 3. When TTS is disabled (None), speak is never called and action runs directly.
    let speak_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let speak_called_c = Arc::clone(&speak_called);
    let res2 = run_confirmed_action(
        None,
        move |_| {
            let flag = Arc::clone(&speak_called_c);
            async move {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
        },
        || async { Ok("direct") },
    )
    .await
    .expect("direct execution");
    assert_eq!(res2, "direct");
    assert!(!speak_called.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn voice_trigger_executions_mirror_into_unified_history_entries() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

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

    // Trigger 1: matches seeded "Tocar música" pattern.
    let (status, _, sim_ok) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "Pentelho, toca a música Daft Punk", "dryRun": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sim_ok["recognized"], json!(true));
    assert_eq!(sim_ok["parameters"]["query"], json!("daft punk"));

    // Trigger 2: unmatched private conversation must NOT leak raw text into unified history.
    let (status, _, sim_miss) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "segredo super confidencial", "dryRun": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sim_miss["recognized"], json!(false));

    // Unified GET /api/history?kind=voice returns both mirrored voice trigger entries.
    let (status, _, unified) = send_json(
        &app,
        Method::GET,
        "/api/history?kind=voice&page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = unified["data"].as_array().expect("history data array");
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|e| e["kind"] == "voice"));
    assert!(items.iter().any(|e| {
        e["title"] == "Tocar música"
            && e["status"] == "simulated"
            && e["action"] == "music.play"
            && e["metadata"]["phrase_matched"] == "toca a música {query}"
    }));
    let serialized = serde_json::to_string(&unified).expect("serialize");
    assert!(
        !serialized.contains("segredo super confidencial"),
        "unified history must never store raw speech text"
    );
}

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

#[tokio::test]
async fn regression_whisper_phonetic_wake_variants_still_match_pattern_triggers() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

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

    // Real Whisper transcriptions observed in SQLite history where wake word was slightly altered.
    for (spoken, expected_query) in [
        (
            "Pentelho, Ele tocar música, malonas assassinas.",
            "malonas assassinas",
        ),
        (
            "Pentelho, Peintelho, tocar música, mamonas assassinas.",
            "mamonas assassinas",
        ),
        (
            "Pentelho, tocar musica mamonas assassinas",
            "mamonas assassinas",
        ),
    ] {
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
    }
}
