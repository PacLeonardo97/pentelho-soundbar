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
    let speech_frames = 15usize;
    let silence_frames = 20usize;
    let mut samples =
        Vec::with_capacity((speech_frames + silence_frames) * VOICE_FRAME_SAMPLES_20MS);

    let speech_samples = speech_frames * VOICE_FRAME_SAMPLES_20MS;
    for i in 0..speech_samples {
        let i_u32 = u32::try_from(i).expect("fits u32");
        let t = f64::from(i_u32) / f64::from(VOICE_SAMPLE_RATE_HZ);
        let sig = (2.0 * PI * 300.0 * t).sin() * 9000.0
            + (2.0 * PI * 900.0 * t).sin() * 6000.0
            + (2.0 * PI * 1800.0 * t).sin() * 4000.0;
        #[allow(clippy::cast_possible_truncation)]
        samples.push(sig.round() as i16);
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

    // Reject Whisper / OpenAI / LLM providers.
    for forbidden_stt in ["whisper", "openai", "llm"] {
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

    // Providers endpoint returns real runtime probes (Vosk + Piper + eSpeak NG, no Whisper/OpenAI).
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
    assert!(
        arr.iter()
            .all(|p| p["id"] != "whisper" && p["id"] != "openai")
    );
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

    // Live dispatch (`dryRun: false`) for `sound.play` enqueues into PlaybackManager.
    let (status, _, live_sound) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "toca a buzina", "dryRun": false })),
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

    // Live dispatch (`dryRun: false`) for `playback.volume` updates PlaybackManager volume.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "volume 35", "dryRun": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state.playback.status().volume, 35);

    // Paginated history must NOT contain raw user conversation text ("Daft Punk secreto").
    let (status, _, history) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/history?page=1&limit=10",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["meta"]["total"], json!(3));
    let serialized = history.to_string().to_lowercase();
    assert!(
        !serialized.contains("daft punk secreto"),
        "history must never store full conversations or dynamic user speech"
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
    let recognizer = Arc::new(MockVoskRecognizer::new("pentelho pausa a musica", 0.92));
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
            name: "Pausar".to_owned(),
            description: String::new(),
            phrases: vec!["pausa a música".to_owned()],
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
    assert!(grammar.contains(&"pausa a musica".to_owned()));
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
        matches!(outcomes.as_slice(), [LiveVoiceOutcome::Matched(m)] if m.trigger.action == "music.pause"),
        "expected matched music.pause, got {outcomes:?}"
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
