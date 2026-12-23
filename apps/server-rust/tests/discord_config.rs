use std::collections::HashMap;

use soundbot_server::config::discord::DiscordConfig;

#[test]
fn discord_uses_only_a_token_and_redacts_it() {
    let mut source = HashMap::from([("DISCORD_BOT_TOKEN".to_owned(), "   ".to_owned())]);
    assert!(DiscordConfig::from_env(&source).is_none());

    let token = "fixture-token-do-not-log";
    source.insert("DISCORD_BOT_TOKEN".to_owned(), token.to_owned());
    let config = DiscordConfig::from_env(&source).unwrap();
    assert_eq!(config.token(), token);
    assert!(!format!("{config:?}").contains(token));
}

#[test]
fn guild_id_persists_without_duplicates_or_loss_of_precision() {
    use std::num::NonZeroU64;

    use soundbot_server::infrastructure::{db::Database, repositories::discord::record_guild};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    {
        let db = Database::open(&path).unwrap();
        record_guild(&db, NonZeroU64::MAX).unwrap();
        record_guild(&db, NonZeroU64::MAX).unwrap();
    }
    let db = Database::open(&path).unwrap();
    let ids = db
        .with_conn(|conn| {
            conn.prepare("SELECT guild_id FROM discord_guilds")?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap();
    assert_eq!(ids, [u64::MAX.to_string()]);
}

#[tokio::test]
async fn discord_http_routes_are_mounted_under_api_prefix() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use http_body_util::BodyExt;
    use serde_json::json;
    use soundbot_server::app::{AppState, build_router};
    use soundbot_server::config::env::Environment;
    use soundbot_server::infrastructure::db::Database;
    use tower::ServiceExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let vars = HashMap::from([
        ("NODE_ENV".to_owned(), "test".to_owned()),
        ("ADMIN_USERNAME".to_owned(), "admin".to_owned()),
        ("ADMIN_PASSWORD".to_owned(), "secret123".to_owned()),
        ("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned()),
    ]);
    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let state = AppState::new(env, db).expect("state");
    let app = build_router(state);

    let login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "username": "admin",
                        "password": "secret123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let status_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/discord/status")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let body = status_res.into_body().collect().await.unwrap().to_bytes();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(parsed["enabled"], false);
    assert_eq!(parsed["connected"], false);

    let invalid_join = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/discord/join")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "guildId": "not-a-number",
                        "channelId": "123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_join.status(), StatusCode::BAD_REQUEST);
}

fn seed_target_fixtures(db: &soundbot_server::infrastructure::db::Database) {
    use serde_json::json;
    use soundbot_server::domain::history::{
        HistoryCategory, HistoryMetadata, HistorySource, HistoryStatus, MediaTarget,
        NewHistoryEntry,
    };
    use soundbot_server::infrastructure::repositories::history::HistoryRepository;
    use soundbot_server::infrastructure::repositories::queue::{
        MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
    };

    let queue_repo = MediaQueueRepository::new(db.clone());
    for (id, target) in [
        (
            "00000000-0000-7000-8000-000000000001",
            MediaTarget::TeamSpeak,
        ),
        ("00000000-0000-7000-8000-000000000002", MediaTarget::Discord),
        ("00000000-0000-7000-8000-000000000003", MediaTarget::Web),
    ] {
        queue_repo
            .add(
                &MediaQueueRecord {
                    id: id.to_owned(),
                    kind: "sound".to_owned(),
                    target_adapter: target,
                    resource_id: Some("1".to_owned()),
                    provider: Some("soundboard".to_owned()),
                    payload: json!({ "soundId": 1 }),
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
            .unwrap();
    }

    let history_repo = HistoryRepository::new(db.clone());
    for (title, target) in [
        ("TS Sound", MediaTarget::TeamSpeak),
        ("Discord Sound", MediaTarget::Discord),
        ("Web Sound", MediaTarget::Web),
    ] {
        history_repo
            .record(&NewHistoryEntry {
                category: HistoryCategory::Sound,
                action: "sound.play".to_owned(),
                status: HistoryStatus::Completed,
                title: title.to_owned(),
                resource_id: Some("1".to_owned()),
                queue_item_id: None,
                correlation_id: None,
                requested_by: "admin".to_owned(),
                requested_name: Some("Admin".to_owned()),
                source: HistorySource::Web,
                target_adapter: target,
                channel_id: None,
                provider: Some("soundboard".to_owned()),
                error_message: None,
                metadata: HistoryMetadata::Empty {},
            })
            .unwrap();
    }
}

#[tokio::test]
async fn queue_and_history_are_scoped_by_target_adapter_and_video_rejects_discord() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use http_body_util::BodyExt;
    use serde_json::json;
    use soundbot_server::app::{AppState, build_router};
    use soundbot_server::config::env::Environment;
    use soundbot_server::infrastructure::db::Database;
    use tower::ServiceExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let vars = HashMap::from([
        ("NODE_ENV".to_owned(), "test".to_owned()),
        ("ADMIN_USERNAME".to_owned(), "admin".to_owned()),
        ("ADMIN_PASSWORD".to_owned(), "secret123".to_owned()),
        ("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned()),
    ]);
    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    seed_target_fixtures(&db);
    let state = AppState::new(env, db).expect("state");

    let app = build_router(state);
    let login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "username": "admin",
                        "password": "secret123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    // Queue scoped to Discord returns only the Discord item.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/queue?page=1&limit=20&target=discord")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(parsed["meta"]["total"], 1);
    assert_eq!(parsed["data"][0]["targetAdapter"], "discord");

    // History filtered by target=web returns only the Web item.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/history?page=1&limit=20&target=web")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(parsed["meta"]["total"], 1);
    assert_eq!(parsed["data"][0]["target_adapter"], "web");
    assert_eq!(parsed["data"][0]["title"], "Web Sound");

    // Video endpoints explicitly reject Discord.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/videos/queue?target=discord")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

async fn login_admin(app: &axum::Router) -> String {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use serde_json::json;
    use tower::ServiceExt;

    let login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "username": "admin",
                        "password": "secret123"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn json_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::body::Body;
    use axum::http::{Request, header};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let payload = if let Some(val) = body {
        req = req.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&val).unwrap())
    } else {
        Body::empty()
    };
    let res = app
        .clone()
        .oneshot(req.body(payload).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json_val = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json_val)
}

#[tokio::test]
async fn volumes_are_isolated_per_adapter_for_sounds_music_and_video() {
    use axum::http::StatusCode;
    use serde_json::json;
    use soundbot_server::app::{AppState, build_router};
    use soundbot_server::config::env::Environment;
    use soundbot_server::infrastructure::db::Database;
    use soundbot_server::infrastructure::repositories::soundboard::{
        NewSound, SoundboardRepository,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let vars = HashMap::from([
        ("NODE_ENV".to_owned(), "test".to_owned()),
        ("ADMIN_USERNAME".to_owned(), "admin".to_owned()),
        ("ADMIN_PASSWORD".to_owned(), "secret123".to_owned()),
        ("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned()),
    ]);
    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let sound = SoundboardRepository::new(db.clone())
        .insert_sound(&NewSound {
            name: "Buzina".to_owned(),
            original_filename: "buzina.mp3".to_owned(),
            stored_filename: "buzina.mp3".to_owned(),
            file_path: "buzina.mp3".to_owned(),
            mime_type: "audio/mpeg".to_owned(),
            size_bytes: 1234,
            duration_ms: 1000,
            volume: 50,
        })
        .unwrap();

    let app = build_router(AppState::new(env, db).expect("state"));
    let cookie = login_admin(&app).await;

    let (st, _) = json_request(
        &app,
        "PATCH",
        &format!("/api/sounds/{}", sound.id),
        &cookie,
        Some(json!({ "volume": 85, "target": "discord" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    for (target, expected) in [("discord", 85), ("teamspeak", 50)] {
        let (st, sounds) = json_request(
            &app,
            "GET",
            &format!("/api/sounds?target={target}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(sounds[0]["volume"], expected);
    }

    let (st, _) = json_request(
        &app,
        "POST",
        "/api/music/volume",
        &cookie,
        Some(json!({ "volume": 72, "target": "discord" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, status) = json_request(&app, "GET", "/api/playback/status", &cookie, None).await;
    assert_eq!(status["musicVolumes"]["discord"], 72);
    assert_ne!(status["musicVolumes"]["teamspeak"], 72);

    let (st, video_status) = json_request(
        &app,
        "POST",
        "/api/videos/player/volume",
        &cookie,
        Some(json!({ "volume": 65, "target": "web" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(video_status["volumesByTarget"]["web"], 65);

    let (bad, _) = json_request(
        &app,
        "POST",
        "/api/videos/player/volume",
        &cookie,
        Some(json!({ "volume": 65, "target": "discord" })),
    )
    .await;
    assert_eq!(bad, StatusCode::BAD_REQUEST);
}
