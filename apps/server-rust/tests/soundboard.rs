use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::Path;
use std::process::Stdio;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::audio::playback::{
    build_ffmpeg_opus_args, effective_sound_gain, resolve_record,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::soundboard::{NewSound, SoundboardRepository};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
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

async fn send_multipart(
    app: &axum::Router,
    uri: &str,
    cookie: &str,
    filename: &str,
    content_type: &str,
    data: &[u8],
) -> (StatusCode, Value) {
    let boundary = "----soundbot-test-boundary";
    let mut payload = Vec::new();
    payload.extend_from_slice(
        format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
             Content-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    payload.extend_from_slice(data);
    payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(payload))
        .expect("multipart request");

    let resp = app.clone().oneshot(req).await.expect("response");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn login_admin(app: &axum::Router) -> String {
    let (status, cookie, _) = send_json(
        app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({ "username": "admin", "password": "secret123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookie.expect("session cookie")
}

/// Generates a minimal valid mono 16-bit PCM WAV file containing a 440 Hz sine wave.
fn generate_sine_wav(sample_rate: u32, duration_ms: u32) -> Vec<u8> {
    let num_samples = u32::try_from(u64::from(sample_rate) * u64::from(duration_ms) / 1000)
        .expect("sample count fits u32");
    let data_bytes = num_samples * 2;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);

    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample

    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    let freq = 440.0;
    let amplitude = 24_000.0;
    for i in 0..num_samples {
        let t = f64::from(i) / f64::from(sample_rate);
        let sample = (2.0 * PI * freq * t).sin() * amplitude;
        #[allow(clippy::cast_possible_truncation)]
        let sample_i16 = sample.round() as i16;
        buf.extend_from_slice(&sample_i16.to_le_bytes());
    }
    buf
}

fn insert_wav_sound(state: &AppState, name: &str, volume: i64) -> (i64, std::path::PathBuf) {
    let wav = generate_sine_wav(48_000, 300);
    let stored = format!("{}.wav", uuid::Uuid::new_v4());
    let path = state.env.storage.sounds_dir.join(&stored);
    std::fs::create_dir_all(&state.env.storage.sounds_dir).expect("sounds dir");
    std::fs::write(&path, &wav).expect("write wav");

    let repo = SoundboardRepository::new(state.db.clone());
    let sound = repo
        .insert_sound(&NewSound {
            name: name.to_owned(),
            original_filename: format!("{name}.wav"),
            stored_filename: stored.clone(),
            file_path: stored,
            mime_type: "audio/wav".to_owned(),
            size_bytes: i64::try_from(wav.len()).unwrap_or(0),
            duration_ms: 300,
            volume,
        })
        .expect("insert sound");
    (sound.id, path)
}

async fn transcode_and_measure_rms(input_path: &Path, vol_gain: f64) -> Option<f64> {
    let args = build_ffmpeg_opus_args(&input_path.to_string_lossy(), 1, vol_gain);
    let output = match Command::new("ffmpeg")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => panic!("failed to run ffmpeg encoder: {err}"),
    };
    assert!(
        output.status.success(),
        "ffmpeg opus encode failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.stdout.is_empty(),
        "ffmpeg produced empty Ogg/Opus output"
    );

    let mut decoder = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-f",
            "s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ffmpeg decoder");

    let mut stdin = decoder.stdin.take().expect("decoder stdin");
    stdin
        .write_all(&output.stdout)
        .await
        .expect("write opus to decoder");
    drop(stdin);

    let pcm_output = decoder.wait_with_output().await.expect("decode output");
    assert!(
        pcm_output.status.success(),
        "ffmpeg decode failed: {}",
        String::from_utf8_lossy(&pcm_output.stderr)
    );
    assert!(
        pcm_output.stdout.len() >= 4,
        "decoded PCM unexpectedly empty"
    );

    let (pairs, _) = pcm_output.stdout.as_chunks::<2>();
    let mut sum_sq = 0.0f64;
    for &[lo, hi] in pairs {
        let sample = f64::from(i16::from_le_bytes([lo, hi]));
        sum_sq += sample * sample;
    }
    let count = u32::try_from(pairs.len()).expect("sample count fits u32");
    Some((sum_sq / f64::from(count)).sqrt())
}

fn enqueue_and_resolve(
    state: &AppState,
    sound_id: i64,
) -> soundbot_server::domain::audio::playback::ResolvedAudio {
    state
        .playback
        .enqueue_sound(sound_id, None, "web".to_owned(), None, "web".to_owned())
        .expect("enqueue");
    let rec = state
        .playback
        .queue_repo()
        .take_next_audio()
        .expect("take")
        .expect("record");
    resolve_record(state, &rec).expect("resolve")
}

#[test]
fn effective_sound_gain_combines_global_and_individual_volume() {
    assert!((effective_sound_gain(100, 100) - 1.0).abs() < 1e-9);
    assert!((effective_sound_gain(100, 25) - 0.25).abs() < 1e-9);
    assert!((effective_sound_gain(50, 50) - 0.25).abs() < 1e-9);
    assert!((effective_sound_gain(80, 50) - 0.40).abs() < 1e-9);
    assert!((effective_sound_gain(100, 0) - 0.0).abs() < 1e-9);
    assert!((effective_sound_gain(0, 100) - 0.0).abs() < 1e-9);
    // Out-of-range inputs are safely clamped to [0.0, 1.0].
    assert!((effective_sound_gain(200, 150) - 1.0).abs() < 1e-9);
    assert!((effective_sound_gain(100, -50) - 0.0).abs() < 1e-9);
}

#[tokio::test]
async fn resolve_record_respects_individual_sound_volume_and_settings_sync() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;

    let (sound_id, _) = insert_wav_sound(&state, "airhorn", 50);

    // Set global soundboard volume to 100% via /api/playback/volume.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/playback/volume",
        Some(&cookie),
        Some(json!({ "volume": 100 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Enqueue and resolve at sound volume = 50% (global 100%) => 0.50.
    let resolved1 = enqueue_and_resolve(&state, sound_id);
    assert!(
        (resolved1.volume_gain - 0.50).abs() < 1e-9,
        "expected 0.50 gain at global=100 sound=50, got {}",
        resolved1.volume_gain
    );

    // Change individual sound volume via PATCH /api/sounds/:id (frontend soundbar slider).
    let (status, _, updated) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        Some(json!({ "volume": 20 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["volume"], json!(20));

    let resolved2 = enqueue_and_resolve(&state, sound_id);
    assert!(
        (resolved2.volume_gain - 0.20).abs() < 1e-9,
        "expected 0.20 gain after changing sound volume to 20%, got {}",
        resolved2.volume_gain
    );
    let args2 = build_ffmpeg_opus_args(&resolved2.input_source, 1, resolved2.volume_gain);
    assert!(
        args2.iter().any(|arg| arg == "volume=0.200"),
        "ffmpeg args must pass volume=0.200, got: {args2:?}"
    );

    // Update global soundboard volume via PATCH /api/settings => must sync in-memory PlaybackManager.
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(&cookie),
        Some(json!({ "volume": 50 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state.playback.status().volume, 50);

    let resolved3 = enqueue_and_resolve(&state, sound_id);
    assert!(
        (resolved3.volume_gain - 0.10).abs() < 1e-9,
        "expected 0.10 gain at global=50 sound=20, got {}",
        resolved3.volume_gain
    );

    // Mute individual sound (volume = 0) => gain must be 0.0.
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        Some(json!({ "volume": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resolved4 = enqueue_and_resolve(&state, sound_id);
    assert!((resolved4.volume_gain - 0.0).abs() < 1e-9);
}

#[tokio::test]
async fn ffmpeg_opus_pipeline_attenuates_audio_according_to_sound_volume() {
    let (state, _dir) = test_state();
    state.playback.set_volume(100);
    let (sound_id, wav_path) = insert_wav_sound(&state, "sine-test", 100);

    let gain_full = effective_sound_gain(state.playback.status().volume, 100);
    let Some(rms_full) = transcode_and_measure_rms(&wav_path, gain_full).await else {
        // Skip only if ffmpeg binary is unavailable in this environment.
        return;
    };

    // Update sound volume in DB to 20% and verify decoded Opus RMS drops proportionally.
    let repo = SoundboardRepository::new(state.db.clone());
    repo.update_sound(sound_id, None, Some(20))
        .expect("update sound volume");
    state
        .playback
        .enqueue_sound(sound_id, None, "web".to_owned(), None, "web".to_owned())
        .expect("enqueue");
    let rec = state
        .playback
        .queue_repo()
        .take_next_audio()
        .expect("take")
        .expect("record");
    let resolved_low = resolve_record(&state, &rec).expect("resolve");
    let rms_low = transcode_and_measure_rms(&wav_path, resolved_low.volume_gain)
        .await
        .expect("ffmpeg available");

    let rms_muted = transcode_and_measure_rms(&wav_path, effective_sound_gain(100, 0))
        .await
        .expect("ffmpeg available");

    assert!(
        rms_full > rms_low * 3.0,
        "expected 100% sound volume (rms={rms_full:.1}) to be much louder than 20% (rms={rms_low:.1})"
    );
    assert!(
        rms_low > 100.0,
        "expected 20% sound volume to remain audible (rms={rms_low:.1})"
    );
    assert!(
        rms_muted < 5.0,
        "expected 0% sound volume to be silent (rms={rms_muted:.1})"
    );
}

#[tokio::test]
async fn soundboard_crud_upload_stream_and_validation() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;

    // Upload a real WAV file via multipart POST /api/sounds.
    let wav = generate_sine_wav(48_000, 250);
    let (status, created) = send_multipart(
        &app,
        "/api/sounds",
        &cookie,
        "bruh-effect.wav",
        "audio/wav",
        &wav,
    )
    .await;
    // If ffprobe is missing in the host environment, inspect_audio returns 503; skip only then.
    if status == StatusCode::SERVICE_UNAVAILABLE {
        return;
    }
    assert_eq!(status, StatusCode::OK, "upload failed: {created}");
    let sound_id = created["id"].as_i64().expect("sound id");
    assert_eq!(created["name"], json!("bruh-effect"));
    assert_eq!(created["volume"], json!(50));
    let stored_filename = created["stored_filename"]
        .as_str()
        .expect("stored_filename");
    let stored_path = state.env.storage.sounds_dir.join(stored_filename);
    assert!(
        stored_path.exists(),
        "uploaded sound file must exist on disk"
    );

    // GET /api/sounds and GET /api/sounds/:id
    let (status, _, list) = send_json(&app, Method::GET, "/api/sounds", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().map(Vec::len), Some(1));

    let (status, _, fetched) = send_json(
        &app,
        Method::GET,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["name"], json!("bruh-effect"));

    // GET /api/sounds/:id/stream returns audio bytes.
    let stream_req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/sounds/{sound_id}/stream"))
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .expect("stream req");
    let stream_resp = app.clone().oneshot(stream_req).await.expect("stream resp");
    assert_eq!(stream_resp.status(), StatusCode::OK);
    let stream_bytes = stream_resp
        .into_body()
        .collect()
        .await
        .expect("stream body")
        .to_bytes();
    assert_eq!(stream_bytes.len(), wav.len());

    // PATCH /api/sounds/:id updates name & volume.
    let (status, _, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        Some(json!({ "name": "Bruh Loud", "volume": 85 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["name"], json!("Bruh Loud"));
    assert_eq!(patched["volume"], json!(85));

    // DELETE /api/sounds/:id deletes DB record and file from disk.
    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !stored_path.exists(),
        "deleted sound file must be removed from disk"
    );

    let (status, _, _) = send_json(
        &app,
        Method::GET,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn soundboard_patch_rejects_invalid_volume_and_name() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;
    let (sound_id, _) = insert_wav_sound(&state, "valid-name", 50);

    for invalid_body in [
        json!({ "volume": 101 }),
        json!({ "volume": -1 }),
        json!({ "name": "   " }),
    ] {
        let (status, _, _) = send_json(
            &app,
            Method::PATCH,
            &format!("/api/sounds/{sound_id}"),
            Some(&cookie),
            Some(invalid_body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn soundboard_rejects_invalid_upload_without_leaving_temp_files() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;

    let (status, _) = send_multipart(
        &app,
        "/api/sounds",
        &cookie,
        "not-really-audio.mp3",
        "audio/mpeg",
        b"this is definitely not valid audio data",
    )
    .await;
    assert!(
        status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY,
        "expected 400/422 for corrupt audio upload, got {status}"
    );

    if state.env.storage.sounds_dir.exists() {
        let remaining: Vec<_> = std::fs::read_dir(&state.env.storage.sounds_dir)
            .expect("read sounds_dir")
            .collect();
        assert_eq!(
            remaining.len(),
            0,
            "failed upload must clean up temporary files"
        );
    }
}

#[tokio::test]
async fn soundboard_delete_blocks_when_linked_to_command_and_succeeds_after_unlink() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;

    let (sound_id, _) = insert_wav_sound(&state, "boom", 70);

    let (status, _, cmd) = send_json(
        &app,
        Method::POST,
        "/api/commands",
        Some(&cookie),
        Some(json!({
            "name": "Boom",
            "trigger": "boom",
            "sound_id": sound_id,
            "enabled": true,
            "cooldown_seconds": 5
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cmd_id = cmd["id"].as_i64().expect("command id");

    // Cannot delete sound while linked to a command.
    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Delete command first, then deleting the sound succeeds.
    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/commands/{cmd_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/sounds/{sound_id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn soundboard_playback_enqueue_volume_validation_and_command_cooldown() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;

    let (sound_id, _) = insert_wav_sound(&state, "clap", 60);

    state.playback.set_volume(50);
    state.playback.set_music_volume(0);

    // Non-existent and invalid sound IDs are rejected.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/playback/play",
        Some(&cookie),
        Some(json!({ "soundId": 99_999 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/playback/play",
        Some(&cookie),
        Some(json!({ "soundId": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Valid sound enqueues onto the unified media queue.
    let (status, _, item) = send_json(
        &app,
        Method::POST,
        "/api/playback/play",
        Some(&cookie),
        Some(json!({ "soundId": sound_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(item["soundId"], json!(sound_id));

    let (status, _, queue) = send_json(
        &app,
        Method::GET,
        "/api/playback/queue",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(queue.as_array().map(Vec::len), Some(1));

    // Global soundboard volume validation.
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/playback/volume",
        Some(&cookie),
        Some(json!({ "volume": 101 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Command execution respects cooldown_seconds (second immediate call returns 429).
    let (status, _, cmd) = send_json(
        &app,
        Method::POST,
        "/api/commands",
        Some(&cookie),
        Some(json!({
            "name": "Clap",
            "trigger": "clap",
            "sound_id": sound_id,
            "enabled": true,
            "cooldown_seconds": 30
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cmd_id = cmd["id"].as_i64().expect("cmd id");

    let (status, _, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/commands/{cmd_id}/execute"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/commands/{cmd_id}/execute"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    assert_playback_rms(&state, &app, &cookie, sound_id).await;
}

async fn assert_playback_rms(state: &AppState, app: &axum::Router, cookie: &str, sound_id: i64) {
    let queue = state.playback.queue_repo();
    let (_, path) = insert_wav_sound(state, "reference", 100);
    let reference = transcode_and_measure_rms(&path, 1.0).await.unwrap();
    for music_volume in [0, 100] {
        state.playback.set_music_volume(music_volume);
        if music_volume == 100 {
            let (status, _, _) = send_json(
                app,
                Method::POST,
                "/api/playback/play",
                Some(cookie),
                Some(json!({ "soundId": sound_id })),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
        }
        for _ in 0..if music_volume == 0 { 2 } else { 1 } {
            let record = queue.take_next_audio().unwrap().unwrap();
            let audio = resolve_record(state, &record).unwrap();
            let rms = transcode_and_measure_rms(Path::new(&audio.input_source), audio.volume_gain)
                .await
                .unwrap();
            assert!(
                (0.25..0.35).contains(&(rms / reference)),
                "gain: {}",
                rms / reference
            );
        }
    }
}

#[tokio::test]
async fn multipart_metadata_after_file_and_validation_cleanup() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;
    let wav = generate_sine_wav(48_000, 250);
    for volume in ["101", "37"] {
        let mut body = b"--sounds\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.wav\"\r\nContent-Type: audio/wav\r\n\r\n".to_vec();
        body.extend_from_slice(&wav);
        body.extend_from_slice(format!(
            "\r\n--sounds\r\nContent-Disposition: form-data; name=\"volume\"\r\n\r\n{volume}\r\n--sounds\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nMeu som\r\n--sounds--\r\n"
        ).as_bytes());
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/sounds")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=sounds")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        if volume == "101" {
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(
                std::fs::read_dir(&state.env.storage.sounds_dir)
                    .unwrap()
                    .count(),
                0
            );
        } else {
            assert_eq!(response.status(), StatusCode::OK);
            let repo = SoundboardRepository::new(state.db.clone());
            let sounds = repo.list_sounds().unwrap();
            assert_eq!(sounds.len(), 1);
            assert_eq!(sounds[0].volume, 37);
            assert_eq!(sounds[0].name, "Meu som");
        }
    }
}

#[tokio::test]
async fn sound_delete_rejects_directory_and_allows_missing_file() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;
    let (id, path) = insert_wav_sound(&state, "broken-path", 50);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let uri = format!("/api/sounds/{id}");
    let (status, _, _) = send_json(&app, Method::DELETE, &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let repo = SoundboardRepository::new(state.db.clone());
    assert!(repo.get_sound(id).unwrap().is_some());
    assert!(path.is_dir());
    std::fs::remove_dir(&path).unwrap();
    let (status, _, _) = send_json(&app, Method::DELETE, &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(repo.get_sound(id).unwrap().is_none());
}

#[tokio::test]
async fn sound_event_uses_persisted_gain_and_filters_channel() {
    use soundbot_server::domain::chat_handler::dispatch_sound_event;
    use soundbot_server::infrastructure::repositories::events::{
        EventsRepository, NewEventTrigger,
    };
    use soundbot_server::infrastructure::teamspeak::client::TsUser;

    let (state, _dir) = test_state();
    state.playback.set_volume(80);
    let (sound_id, _) = insert_wav_sound(&state, "event", 25);
    EventsRepository::new(state.db.clone())
        .create(&NewEventTrigger {
            event_type: "user.moved".to_owned(),
            target_uid: Some("fixture".to_owned()),
            channel_id: Some("2".to_owned()),
            sound_id,
            enabled: true,
        })
        .expect("create trigger");
    let mut user = TsUser {
        id: 1,
        uid: "fixture".to_owned(),
        name: "Fixture".to_owned(),
        channel_id: "1".to_owned(),
    };
    dispatch_sound_event(&state, "user.moved", &user).expect("dispatch");
    let queue = state.playback.queue_repo();
    assert!(queue.take_next_audio().unwrap().is_none());

    user.channel_id = "2".to_owned();
    dispatch_sound_event(&state, "user.moved", &user).expect("dispatch");
    let record = queue.take_next_audio().unwrap().expect("queued sound");
    assert_eq!(record.request.source, "event");
    let audio = resolve_record(&state, &record).expect("resolve");
    let path = Path::new(&audio.input_source);
    let reference = transcode_and_measure_rms(path, 1.0).await.unwrap();
    let measured = transcode_and_measure_rms(path, audio.volume_gain)
        .await
        .unwrap();
    assert!((0.15..0.25).contains(&(measured / reference)));
    assert!((audio.volume_gain - 0.2).abs() < 1e-9);
}

#[tokio::test]
async fn sound_delete_resumes_staged_file() {
    let (state, _dir) = test_state();
    let (id, path) = insert_wav_sound(&state, "interrupted", 50);
    let root = &state.env.storage.sounds_dir;
    let staged = root.join(format!(".sound-delete-{id}"));
    std::fs::rename(path, &staged).unwrap();
    let repo = SoundboardRepository::new(state.db.clone());
    repo.delete_sound_file(id, root).expect("resume deletion");
    assert!(!staged.exists());
    assert!(repo.get_sound(id).unwrap().is_none());
}

#[tokio::test]
async fn multipart_trim_persists_only_the_selected_audio() {
    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;
    let mut wav = generate_sine_wav(48_000, 15_000);
    // Silence the final five seconds so output content also confirms the seek.
    wav[44 + 48_000 * 2 * 10..].fill(0);
    let mut unsupported = wav.clone();
    unsupported[22..24].copy_from_slice(&9u16.to_le_bytes());
    unsupported[28..32].copy_from_slice(&(48_000u32 * 18).to_le_bytes());
    unsupported[32..34].copy_from_slice(&18u16.to_le_bytes());

    for (start, end, expected) in [
        ("0", "5000", StatusCode::OK),
        ("4001", "9001", StatusCode::OK),
        ("10000", "15000", StatusCode::OK),
        ("-1", "1000", StatusCode::BAD_REQUEST),
        ("8000", "8000", StatusCode::BAD_REQUEST),
        ("9000", "8000", StatusCode::BAD_REQUEST),
        ("10000", "15001", StatusCode::BAD_REQUEST),
        ("10000", "", StatusCode::BAD_REQUEST),
        ("0", "500", StatusCode::BAD_REQUEST),
        ("0", "600", StatusCode::INTERNAL_SERVER_ERROR),
    ] {
        let mut body = format!(
            "--trim\r\nContent-Disposition: form-data; name=\"trim_start_ms\"\r\n\r\n{start}\r\n--trim\r\nContent-Disposition: form-data; name=\"file\"; filename=\"original.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        ).into_bytes();
        if end == "600" {
            state.db.with_conn(|conn| conn.execute_batch(
                "CREATE TRIGGER reject_trim BEFORE INSERT ON sounds BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
            )).unwrap();
        }
        let repo = SoundboardRepository::new(state.db.clone());
        let count = repo.list_sounds().unwrap().len();
        body.extend_from_slice(if end == "500" { &unsupported } else { &wav });
        if !end.is_empty() {
            body.extend_from_slice(format!("\r\n--trim\r\nContent-Disposition: form-data; name=\"trim_end_ms\"\r\n\r\n{end}").as_bytes());
        }
        body.extend_from_slice(b"\r\n--trim\r\nContent-Disposition: form-data; name=\"volume\"\r\n\r\n37\r\n--trim--\r\n");
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/sounds")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=trim")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
        let root = &state.env.storage.sounds_dir;
        if status == StatusCode::OK {
            let sound: Value = serde_json::from_slice(&bytes).unwrap();
            let path = root.join(sound["stored_filename"].as_str().unwrap());
            let info = soundbot_server::infrastructure::audio_probe::inspect_audio(&path, 20)
                .await
                .unwrap();
            let rms = transcode_and_measure_rms(&path, 1.0).await.unwrap();
            if start == "10000" {
                assert!(rms < 5.0, "end of file should remain silent: {rms}");
            } else {
                assert!(rms > 100.0, "selected tone should remain audible: {rms}");
            }
            assert_eq!(info.duration_ms, 5000);
            assert_eq!(sound["duration_ms"], 5000);
            assert_eq!(sound["size_bytes"], std::fs::metadata(&path).unwrap().len());
            assert_eq!(sound["volume"], 37);
            assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
            std::fs::remove_file(path).unwrap();
        } else {
            assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
            assert_eq!(repo.list_sounds().unwrap().len(), count);
        }
    }
}

#[tokio::test]
async fn trimmer_accepts_each_supported_container() {
    use soundbot_server::infrastructure::audio_probe::{inspect_audio, trim_audio};

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source.wav");
    std::fs::write(&input, generate_sine_wav(48_000, 900)).unwrap();
    for (extension, encoder) in [
        ("mp3", "libmp3lame"),
        ("ogg", "libopus"),
        ("wav", "pcm_s16le"),
        ("flac", "flac"),
        ("m4a", "aac"),
    ] {
        let source = dir.path().join(format!("input.{extension}"));
        let result = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&input)
            .args(["-c:a", encoder])
            .arg(&source)
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            inspect_audio(&source, 2).await.unwrap().extension,
            extension
        );
        let output = dir.path().join(format!("trimmed-{extension}.m4a"));
        trim_audio(&source, &output, 123, 431).await.unwrap();
        let info = inspect_audio(&output, 2).await.unwrap();
        assert_eq!(info.extension, "m4a");
        assert!(
            info.duration_ms.abs_diff(431) <= 1,
            "{extension}: {}",
            info.duration_ms
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn partial_encoder_output_is_never_published() {
    use soundbot_server::infrastructure::audio_probe::trim_audio_with;
    use std::{fs, os::unix::fs::PermissionsExt};
    use streamforge_rs::ffmpeg::{Config, Ffmpeg};

    let directory = tempfile::tempdir().unwrap();
    let encoder = directory.path().join("fixture-ffmpeg");
    let input = directory.path().join("input.wav");
    let output = directory.path().join("output.m4a");
    fs::write(&input, b"fixture input").unwrap();
    fs::write(
        &encoder,
        br#"#!/bin/sh
for output do :; done
printf partial > "$output"
printf partial-output-written >&2
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&encoder, fs::Permissions::from_mode(0o700)).unwrap();
    let ffmpeg = Ffmpeg::new(Config {
        ffmpeg: encoder,
        ..Config::default()
    })
    .unwrap();

    assert!(
        trim_audio_with(&ffmpeg, &input, &output, 0, 500)
            .await
            .is_err()
    );
    assert!(!output.exists());
    assert_eq!(fs::read(&input).unwrap(), b"fixture input");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[tokio::test]
async fn discord_chat_uses_existing_soundboard_commands_and_queue() {
    use std::num::NonZeroU64;

    use soundbot_server::domain::chat_handler::handle_discord_chat_message;

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;
    let (sound_id, _) = insert_wav_sound(&state, "Buzina", 37);
    let (status, _, _) = send_json(
        &app,
        Method::POST,
        "/api/commands",
        Some(&cookie),
        Some(json!({
            "name": "Buzina",
            "trigger": "buzina",
            "sound_id": sound_id,
            "permission": "admin"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let guild = NonZeroU64::new(123).unwrap();
    let user = NonZeroU64::new(456).unwrap();
    let prefix = state.settings.application().prefix;
    let command = format!("{prefix} buzina");
    let reply = handle_discord_chat_message(&state, guild, user, "Fixture", &command, false)
        .await
        .unwrap()
        .unwrap();
    assert!(reply.contains("permissão"));
    let queue = state.playback.queue_repo();
    assert!(queue.take_next_audio().unwrap().is_none());

    handle_discord_chat_message(&state, guild, user, "Fixture", &command, true)
        .await
        .unwrap();
    let record = queue.take_next_audio().unwrap().unwrap();
    assert_eq!(record.request.source, "api");
    assert_eq!(record.request.requested_by, "discord:123:456");
    let audio = resolve_record(&state, &record).unwrap();
    assert_eq!(audio.item.sound_id, sound_id);
    assert!(
        (audio.volume_gain - effective_sound_gain(state.playback.status().volume, 37)).abs() < 1e-9
    );
}
