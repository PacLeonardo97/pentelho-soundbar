use std::collections::HashMap;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rusqlite::params;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::audio::playback::PlaybackManager;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::music_provider::normalize_youtube_video_url;
use soundbot_server::infrastructure::repositories::music::{MusicRepository, NewMusicTrack};
use soundbot_server::infrastructure::repositories::soundboard::{NewSound, SoundboardRepository};
use soundbot_server::infrastructure::repositories::video::{NewVideo, VideoRepository};
use tower::ServiceExt;
use uuid::Uuid;

fn test_state() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::new();
    vars.insert("NODE_ENV".to_owned(), "test".to_owned());
    vars.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    vars.insert("ADMIN_PASSWORD".to_owned(), "secret123".to_owned());
    vars.insert("JWT_SECRET".to_owned(), "jwt-secret-test".to_owned());
    vars.insert("TS_HOST".to_owned(), "127.0.0.1".to_owned());
    vars.insert(
        "DATA_DIR".to_owned(),
        dir.path().to_string_lossy().into_owned(),
    );
    let env = Environment::from_map(&vars, dir.path()).expect("valid env");
    let db = Database::open_in_memory().expect("in-memory db");
    let state = AppState::new(env, db).expect("app state");
    (state, dir)
}

async fn send(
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

async fn login(app: &axum::Router) -> String {
    let (status, cookie, _) = send(
        app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({ "username": "admin", "password": "secret123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookie.expect("cookie")
}

/// Regression for Bug 1:
/// Clicking play on a music track must wake the playback worker and automatically
/// consume the track from `media_queue` rather than leaving it stuck in the queue.
#[tokio::test]
async fn bug1_music_queue_automatically_starts_via_playback_worker() {
    let (state, _dir) = test_state();
    let track = MusicRepository::new(state.db.clone())
        .save_track(&NewMusicTrack {
            provider: "youtube".to_owned(),
            provider_id: "BZmHecQXjcY".to_owned(),
            title: "Regression Track".to_owned(),
            artist: Some("Artist".to_owned()),
            album: None,
            duration_ms: Some(120_000),
            thumbnail: None,
            url: "http://127.0.0.1:1/unreachable".to_owned(),
            playable: true,
        })
        .expect("save track");

    // Keep yt-dlp timeout short so offline test fails fast after dequeueing.
    state
        .settings
        .update_operational(None, None)
        .expect("settings");

    let mut ws_rx = state.ws_tx.subscribe();
    PlaybackManager::spawn_worker(state.clone());

    state
        .playback
        .enqueue_music(
            track.id,
            "web".to_owned(),
            Some("admin".to_owned()),
            "web".to_owned(),
        )
        .expect("enqueue music");

    // Wait up to 5s for the worker to pop the track from `media_queue` and emit an event.
    let mut saw_worker_event = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if state.playback.queue_repo().count().unwrap_or(1) == 0 && saw_worker_event {
            break;
        }
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(250), ws_rx.recv()).await
            && matches!(
                env.event_type.as_str(),
                "playback.started" | "playback.error" | "queue.updated"
            )
        {
            saw_worker_event = true;
        }
    }

    assert_eq!(
        state.playback.queue_repo().count().expect("queue count"),
        0,
        "music item must be popped automatically by PlaybackManager worker"
    );
    assert!(
        saw_worker_event,
        "playback worker must emit playback/queue WebSocket events when processing music"
    );
}

/// Regression for Bug 2:
/// `GET /api/videos/history?page=1&limit=20` must read video metadata and `requested_by`
/// from the unified `history` table without returning a 500 database error.
#[tokio::test]
async fn bug2_video_history_endpoint_returns_paginated_video_json_records() {
    let (state, _dir) = test_state();
    let hist_id_1 = Uuid::now_v7().to_string();
    let hist_id_2 = Uuid::now_v7().to_string();

    let video_payload_1 = json!({
        "id": "BZmHecQXjcY",
        "provider": "youtube",
        "title": "YouTube Demo",
        "sourceUrl": "https://www.youtube.com/watch?v=BZmHecQXjcY",
        "duration": 185.0
    });
    let video_payload_2 = json!({
        "id": Uuid::now_v7().to_string(),
        "provider": "local",
        "title": "Local Demo",
        "duration": 42.0
    });

    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO history(id, category, action, status, title, requested_by, source, provider, error_message, metadata_json, created_at, updated_at) \
                 VALUES (?1, 'video', 'video.play', 'completed', 'YouTube Demo', 'admin', 'web', 'youtube', NULL, ?2, '2026-12-01T10:00:00.000Z', '2026-12-01T10:00:00.000Z')",
                params![hist_id_1, json!({ "video": video_payload_1 }).to_string()],
            )?;
            conn.execute(
                "INSERT INTO history(id, category, action, status, title, requested_by, source, provider, error_message, metadata_json, created_at, updated_at) \
                 VALUES (?1, 'video', 'video.play', 'error', 'Local Demo', 'web', 'web', 'local', 'stream interrupted', ?2, '2026-12-01T11:00:00.000Z', '2026-12-01T11:00:00.000Z')",
                params![hist_id_2, json!({ "video": video_payload_2 }).to_string()],
            )?;
            Ok(())
        })
        .expect("insert unified video history rows");

    let app = build_router(state);
    let cookie = login(&app).await;

    let (status, _, body) = send(
        &app,
        Method::GET,
        "/api/videos/history?page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["meta"]["page"], 1);
    assert_eq!(body["meta"]["limit"], 20);
    assert_eq!(body["meta"]["total"], 2);
    assert_eq!(body["data"].as_array().expect("data array").len(), 2);

    // Ordered by played_at DESC: hist_id_2 (11:00) first, hist_id_1 (10:00) second.
    assert_eq!(body["data"][0]["id"], hist_id_2);
    assert_eq!(body["data"][0]["status"], "error");
    assert_eq!(body["data"][0]["requestedBy"], "web");
    assert_eq!(body["data"][0]["error"], "stream interrupted");
    assert_eq!(body["data"][0]["video"]["title"], "Local Demo");

    assert_eq!(body["data"][1]["id"], hist_id_1);
    assert_eq!(body["data"][1]["status"], "completed");
    assert_eq!(body["data"][1]["requestedBy"], "admin");
    assert_eq!(body["data"][1]["video"]["title"], "YouTube Demo");
    assert_eq!(
        body["data"][1]["video"]["sourceUrl"],
        "https://www.youtube.com/watch?v=BZmHecQXjcY"
    );
}

/// Regression for Bug 3:
/// `GET /api/videos/search` must honor `provider=youtube` (instead of querying only local SQLite),
/// reject unsupported providers with 400, and enforce `videoYoutubeEnabled`.
#[tokio::test]
async fn bug3_youtube_video_search_provider_routing_and_guards() {
    let (state, _dir) = test_state();
    VideoRepository::new(state.db.clone())
        .insert(&NewVideo {
            id: Uuid::new_v4().to_string(),
            title: "Local Clip".to_owned(),
            description: "only local".to_owned(),
            stored_filename: "clip.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            duration: 15.0,
            width: 1280,
            height: 720,
            fps: 24.0,
            size_bytes: 2048,
        })
        .expect("insert local video");

    // Disable YouTube videos to deterministically verify provider=youtube routes to the YouTube branch (503)
    // rather than falling through to the local DB (200 with 0 results).
    let mut app_cfg = state.settings.application();
    app_cfg.video_youtube_enabled = false;
    state
        .settings
        .update_application(app_cfg)
        .expect("disable youtube video");

    let app = build_router(state);
    let cookie = login(&app).await;

    let (s_local, _, local_body) = send(
        &app,
        Method::GET,
        "/api/videos/search?provider=local&q=Local&page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s_local, StatusCode::OK);
    assert_eq!(local_body["meta"]["total"], 1);
    assert_eq!(local_body["data"][0]["provider"], "local");

    let (s_yt, _, yt_body) = send(
        &app,
        Method::GET,
        "/api/videos/search?provider=youtube&q=lofi&page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s_yt, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        yt_body["error"]
            .as_str()
            .unwrap_or("")
            .contains("YouTube desativados")
    );

    let (s_bad, _, _) = send(
        &app,
        Method::GET,
        "/api/videos/search?provider=vimeo&q=test&page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s_bad, StatusCode::BAD_REQUEST);
}

/// Regression for Bug 4:
/// Adding a `YouTube` video by URL with query parameters such as
/// `https://www.youtube.com/watch?v=BZmHecQXjcY&t=1s` must normalize cleanly to the canonical URL,
/// while invalid or missing URLs are rejected with HTTP 400.
#[tokio::test]
async fn bug4_youtube_url_with_timestamp_normalization_and_validation() {
    let (id, canonical) =
        normalize_youtube_video_url("https://www.youtube.com/watch?v=BZmHecQXjcY&t=1s")
            .expect("valid timestamped youtube watch url");
    assert_eq!(id, "BZmHecQXjcY");
    assert_eq!(canonical, "https://www.youtube.com/watch?v=BZmHecQXjcY");

    let (id_short, canonical_short) =
        normalize_youtube_video_url("https://youtu.be/BZmHecQXjcY?si=abc&t=1s")
            .expect("valid youtu.be url");
    assert_eq!(id_short, "BZmHecQXjcY");
    assert_eq!(canonical_short, canonical);

    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login(&app).await;

    // Missing sourceUrl must return 400.
    let (s_missing, _, _) = send(
        &app,
        Method::POST,
        "/api/videos/queue",
        Some(&cookie),
        Some(json!({ "provider": "youtube", "target": "teamspeak" })),
    )
    .await;
    assert_eq!(s_missing, StatusCode::BAD_REQUEST);

    // Non-YouTube / SSRF URL must return 400.
    let (s_ssrf, _, _) = send(
        &app,
        Method::POST,
        "/api/videos/player/play",
        Some(&cookie),
        Some(json!({
            "provider": "youtube",
            "sourceUrl": "https://evil.example/watch?v=BZmHecQXjcY&t=1s",
            "target": "teamspeak"
        })),
    )
    .await;
    assert_eq!(s_ssrf, StatusCode::BAD_REQUEST);
}

/// Regression for Bug 5:
/// Clicking transmit on a soundboard sound (`POST /api/playback/play`) must automatically
/// wake the playback worker, consume the queued sound, emit `playback.started`, and record history.
#[tokio::test]
async fn bug5_soundboard_play_automatically_consumes_queue_and_broadcasts_started() {
    let (state, _dir) = test_state();

    // Create a dummy sound file inside sounds_dir so scoped-path validation passes.
    let sound_file = state.env.storage.sounds_dir.join("teste.mp3");
    std::fs::write(&sound_file, b"ID3-dummy-bytes").expect("write dummy sound file");

    let sound = SoundboardRepository::new(state.db.clone())
        .insert_sound(&NewSound {
            name: "Teste Soundboard".to_owned(),
            original_filename: "teste.mp3".to_owned(),
            stored_filename: "teste.mp3".to_owned(),
            file_path: "teste.mp3".to_owned(),
            mime_type: "audio/mpeg".to_owned(),
            size_bytes: 15,
            duration_ms: 1000,
            volume: 80,
        })
        .expect("insert sound");

    let mut ws_rx = state.ws_tx.subscribe();
    PlaybackManager::spawn_worker(state.clone());

    let app = build_router(state.clone());
    let cookie = login(&app).await;

    let (status, _, played) = send(
        &app,
        Method::POST,
        "/api/playback/play",
        Some(&cookie),
        Some(json!({ "soundId": sound.id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(played["soundId"], sound.id);

    let mut saw_started = false;
    let mut saw_ended_or_error = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && !(saw_started && saw_ended_or_error) {
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(250), ws_rx.recv()).await {
            if env.event_type == "playback.started" {
                assert_eq!(env.payload["item"]["soundId"], sound.id);
                assert_eq!(env.payload["item"]["title"], "Teste Soundboard");
                saw_started = true;
            } else if matches!(
                env.event_type.as_str(),
                "playback.ended" | "playback.error" | "playback.stopped"
            ) {
                saw_ended_or_error = true;
            }
        }
    }

    assert!(
        saw_started,
        "soundboard sound must automatically emit playback.started via PlaybackManager worker"
    );
    assert!(
        saw_ended_or_error,
        "soundboard playback lifecycle must complete cleanly when bot is disconnected"
    );
    assert_eq!(
        state.playback.queue_repo().count().expect("queue count"),
        0,
        "soundboard sound must not remain stuck in media_queue"
    );

    let history_count: i64 = state
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM history WHERE category = 'sound' AND resource_id = ?1",
                params![sound.id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("query unified history");
    assert_eq!(history_count, 1, "soundboard playback must record history");
}
