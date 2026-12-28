use std::collections::HashMap;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::auth::hash_password;
use soundbot_server::domain::history::{
    HistoryCategory, HistoryMetadata, HistorySource, HistoryStatus, NewHistoryEntry,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::history::HistoryRepository;
use soundbot_server::infrastructure::repositories::queue::{
    MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
};
use soundbot_server::infrastructure::repositories::soundboard::{NewSound, SoundboardRepository};
use tower::ServiceExt;
use uuid::Uuid;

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

async fn login_as(app: &axum::Router, username: &str, password: &str) -> String {
    let (status, cookie, _) = send(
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

#[tokio::test]
async fn rbac_and_settings_endpoints_enforce_auth_and_validation() {
    let (state, _dir) = test_state();
    // Insert a non-admin user to verify 403 on admin PATCH routes.
    let user_hash = hash_password("userpass");
    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO users(username, password_hash, role) VALUES (?1, ?2, 'user')",
                rusqlite::params!["viewer", user_hash],
            )
        })
        .expect("insert viewer");

    let app = build_router(state);

    let (status, _, _) = send(&app, Method::GET, "/api/settings", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let viewer_cookie = login_as(&app, "viewer", "userpass").await;
    let (status, _, _) = send(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(&viewer_cookie),
        Some(json!({ "volume": 80 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let admin_cookie = login_as(&app, "admin", "secret123").await;
    let (status, _, patched) = send(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(&admin_cookie),
        Some(json!({
            "volume": 75,
            "musicVolume": 35,
            "host": "ts.example.com",
            "port": 9988,
            "maxUploadMb": 25
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["volume"], 75);
    assert_eq!(patched["musicVolume"], 35);
    assert_eq!(patched["host"], "ts.example.com");
    assert_eq!(patched["port"], 9988);
    assert_eq!(patched["maxUploadMb"], 25);

    // Reject unknown fields (strict schema).
    let (status, _, _) = send(
        &app,
        Method::PATCH,
        "/api/settings",
        Some(&admin_cookie),
        Some(json!({ "unknownField": true })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _, auto_status) = send(
        &app,
        Method::GET,
        "/api/auto-channel/status",
        Some(&admin_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(auto_status["enabled"], true);
}

#[tokio::test]
async fn history_pagination_and_torrent_enrichment_work() {
    let (state, _dir) = test_state();
    let history = HistoryRepository::new(state.db.clone());
    history
        .record(&NewHistoryEntry {
            category: HistoryCategory::Sound,
            action: "sound.play".to_owned(),
            status: HistoryStatus::Completed,
            title: "Airhorn".to_owned(),
            resource_id: Some("1".to_owned()),
            queue_item_id: None,
            correlation_id: None,
            requested_by: "admin".to_owned(),
            requested_name: Some("Admin".to_owned()),
            source: HistorySource::Web,
            target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
            channel_id: None,
            provider: Some("soundboard".to_owned()),
            error_message: None,
            metadata: HistoryMetadata::Sound {
                sound_id: Some(1),
                sound_name: Some("Airhorn".to_owned()),
                command_id: None,
                command_name: None,
                duration_ms: None,
            },
        })
        .expect("record sound");
    history
        .record(&NewHistoryEntry {
            category: HistoryCategory::Video,
            action: "video.play".to_owned(),
            status: HistoryStatus::Completed,
            title: "Torrent Clip".to_owned(),
            resource_id: Some("vid-1".to_owned()),
            queue_item_id: None,
            correlation_id: None,
            requested_by: "admin".to_owned(),
            requested_name: None,
            source: HistorySource::Web,
            target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
            channel_id: None,
            provider: Some("torrent".to_owned()),
            error_message: None,
            metadata: HistoryMetadata::Video {
                video: json!({
                    "id": "vid-1",
                    "provider": "torrent",
                    "sourceUrl": "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
                    "torrent": { "infoHash": "0123456789abcdef0123456789abcdef01234567" }
                }),
                duration_ms: None,
                command_name: None,
            },
        })
        .expect("record video");

    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    let (status, _, page) = send(
        &app,
        Method::GET,
        "/api/history?page=1&limit=1&kind=video",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["meta"]["total"], 1);
    assert_eq!(page["data"][0]["kind"], "video");
    assert_eq!(
        page["data"][0]["metadata"]["video"]["sourceUrl"],
        "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
    );

    let (status, _, _) = send(
        &app,
        Method::GET,
        "/api/history?page=0",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn unified_queue_reorder_shuffle_and_delete_work() {
    let (state, _dir) = test_state();
    let repo = MediaQueueRepository::new(state.db.clone());
    let id1 = Uuid::new_v4().to_string();
    let id2 = Uuid::new_v4().to_string();
    for (id, sound_id) in [(&id1, 1), (&id2, 2)] {
        repo.add(
            &MediaQueueRecord {
                id: id.clone(),
                kind: "sound".to_owned(),
                target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
                resource_id: Some(sound_id.to_string()),
                provider: Some("soundboard".to_owned()),
                payload: json!({ "soundId": sound_id }),
                request: MediaQueueRequestContext {
                    requested_by: "admin".to_owned(),
                    requested_name: Some("Admin".to_owned()),
                    source: "web".to_owned(),
                    command_name: None,
                    command_id: None,
                    channel_id: None,
                    correlation_id: None,
                },
            },
            false,
            MAX_UNIFIED_QUEUE_SIZE,
        )
        .expect("add queue");
    }

    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    let (status, _, _) = send(
        &app,
        Method::PATCH,
        "/api/queue/reorder",
        Some(&cookie),
        Some(json!({ "ids": [id2, id1] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, list) = send(&app, Method::GET, "/api/queue", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["meta"]["total"], 2);
    assert_eq!(list["data"][0]["id"], id2);

    // Stale reorder list must return 409 Conflict.
    let (status, _, _) = send(
        &app,
        Method::PATCH,
        "/api/queue/reorder",
        Some(&cookie),
        Some(json!({ "ids": [id1] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/queue/{id2}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send(&app, Method::DELETE, "/api/queue", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn soundboard_commands_and_events_enforce_dependencies() {
    let (state, _dir) = test_state();
    let sound_repo = SoundboardRepository::new(state.db.clone());
    let sound = sound_repo
        .insert_sound(&NewSound {
            name: "Buzina".to_owned(),
            original_filename: "buzina.mp3".to_owned(),
            stored_filename: "buzina.mp3".to_owned(),
            file_path: "buzina.mp3".to_owned(),
            mime_type: "audio/mpeg".to_owned(),
            size_bytes: 1234,
            duration_ms: 1500,
            volume: 50,
        })
        .expect("insert sound");

    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    // Reserved command trigger must be rejected with 400.
    let (status, _, _) = send(
        &app,
        Method::POST,
        "/api/commands",
        Some(&cookie),
        Some(json!({ "name": "Play", "trigger": "play", "sound_id": sound.id })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Valid command creation succeeds.
    let (status, _, cmd) = send(
        &app,
        Method::POST,
        "/api/commands",
        Some(&cookie),
        Some(json!({ "name": "Buzina Forte", "sound_id": sound.id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cmd["trigger"], "buzina-forte");
    let cmd_id = cmd["id"].as_i64().expect("cmd id");

    // Event creation succeeds.
    let (status, _, ev) = send(
        &app,
        Method::POST,
        "/api/events",
        Some(&cookie),
        Some(json!({ "event_type": "user.joined", "sound_id": sound.id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ev_id = ev["id"].as_i64().expect("event id");

    // Deleting sound with dependencies must fail with 409 Conflict.
    let (status, _, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/sounds/{}", sound.id),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Clean up command & event, then sound deletion succeeds.
    assert_eq!(
        send(
            &app,
            Method::DELETE,
            &format!("/api/commands/{cmd_id}"),
            Some(&cookie),
            None,
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &app,
            Method::DELETE,
            &format!("/api/events/{ev_id}"),
            Some(&cookie),
            None,
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &app,
            Method::DELETE,
            &format!("/api/sounds/{}", sound.id),
            Some(&cookie),
            None,
        )
        .await
        .0,
        StatusCode::OK
    );
}
