use std::collections::HashMap;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::infrastructure::db::Database;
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

#[tokio::test]
async fn bot_audio_and_music_endpoints_work() {
    let (state, _dir) = test_state();
    let sound = SoundboardRepository::new(state.db.clone())
        .insert_sound(&NewSound {
            name: "Horn".to_owned(),
            original_filename: "horn.mp3".to_owned(),
            stored_filename: "horn.mp3".to_owned(),
            file_path: "horn.mp3".to_owned(),
            mime_type: "audio/mpeg".to_owned(),
            size_bytes: 512,
            duration_ms: 800,
            volume: 60,
        })
        .expect("sound");
    let track = MusicRepository::new(state.db.clone())
        .save_track(&NewMusicTrack {
            provider: "youtube".to_owned(),
            provider_id: "dQw4w9WgXcQ".to_owned(),
            title: "Demo Track".to_owned(),
            artist: Some("Artist".to_owned()),
            album: None,
            duration_ms: Some(180_000),
            thumbnail: None,
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_owned(),
            playable: true,
        })
        .expect("track");

    let app = build_router(state);
    let cookie = login(&app).await;

    let (s, _, bot) = send(&app, Method::GET, "/api/bot/status", Some(&cookie), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(bot["connected"], false);

    let (s, _, disc) = send(
        &app,
        Method::POST,
        "/api/bot/disconnect",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(disc["connected"], false);

    let (s, _, item) = send(
        &app,
        Method::POST,
        "/api/playback/play",
        Some(&cookie),
        Some(json!({ "soundId": sound.id })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(item["soundId"], sound.id);

    let (s, _, rep) = send(
        &app,
        Method::POST,
        "/api/playback/repeat",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(rep["repeat"], "one");

    let (s, _, pl) = send(
        &app,
        Method::POST,
        "/api/music/playlists",
        Some(&cookie),
        Some(json!({ "name": "Favoritas" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let pl_id = pl["id"].as_i64().expect("playlist id");
    assert_eq!(
        send(
            &app,
            Method::POST,
            &format!("/api/music/playlists/{pl_id}/tracks"),
            Some(&cookie),
            Some(json!({ "trackId": track.id })),
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn video_player_torrent_and_openapi_endpoints_work() {
    let (state, _dir) = test_state();
    let video_id = Uuid::new_v4().to_string();
    VideoRepository::new(state.db.clone())
        .insert(&NewVideo {
            id: video_id.clone(),
            title: "Demo Video".to_owned(),
            description: "24fps test".to_owned(),
            stored_filename: "demo.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            duration: 120.0,
            width: 1280,
            height: 720,
            fps: 24.0,
            size_bytes: 4096,
        })
        .expect("video");

    let app = build_router(state);
    let cookie = login(&app).await;

    let (s, _, vp) = send(
        &app,
        Method::POST,
        "/api/videos/player/play",
        Some(&cookie),
        Some(json!({ "provider": "local", "videoId": video_id, "target": "teamspeak" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(vp["fps"], 24);
    assert_eq!(vp["state"], "PLAYING");

    let (s, _, res) = send(
        &app,
        Method::POST,
        "/api/videos/torrent/resolve",
        Some(&cookie),
        Some(json!({
            "magnet": "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Sample+Movie"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(res["metadataStatus"], "declared");
    assert_eq!(res["title"], "Sample Movie");

    let res_id = res["resolutionId"].as_str().expect("res id");
    let (s, _, files) = send(
        &app,
        Method::GET,
        &format!("/api/videos/torrent/resolutions/{res_id}/files"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(files["meta"]["total"], 0);

    let (s, _, vhist) = send(
        &app,
        Method::GET,
        "/api/videos/history?page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(vhist["meta"]["total"], 1);

    let (s, _, openapi) = send(&app, Method::GET, "/docs/json", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(openapi["paths"]["/api/videos/torrent/resolve"].is_object());
}

#[tokio::test]
async fn swagger_ui_assets_and_document_remain_available_after_security_upgrade() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    for (path, content_type, expected) in [
        ("/docs/", "text/html", "swagger-ui"),
        (
            "/docs/swagger-ui-bundle.js",
            "javascript",
            "SwaggerUIBundle",
        ),
        ("/docs/swagger-ui.css", "text/css", ".swagger-ui"),
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .contains(content_type),
            "{path}"
        );
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&bytes).contains(expected), "{path}");
    }
    let (status, _, document) = send(&app, Method::GET, "/docs/json", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(document["paths"]["/api/videos/torrent/resolve"].is_object());
    assert!(document["paths"]["/api/auth/login"].is_object());
}
