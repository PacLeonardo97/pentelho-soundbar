use std::collections::HashMap;
use std::path::Path;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::history::{
    HistoryCategory, HistoryMetadata, HistorySource, HistoryStatus, MediaTarget, NewHistoryEntry,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::history::HistoryRepository;
use soundbot_server::infrastructure::repositories::soundboard::{
    NewCommand, NewSound, SoundboardRepository,
};
use soundbot_server::interfaces::ws::{ReplayResult, WsHub, WsTopic};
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
    let db = Database::open(&dir.path().join("contract.sqlite")).expect("sqlite db");
    let state = AppState::new(env, db).expect("app state");
    (state, dir)
}

async fn login(app: &axum::Router) -> String {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "username": "admin", "password": "secret123" }).to_string(),
        ))
        .expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    resp.headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).to_owned())
        .expect("sid cookie")
}

#[tokio::test]
async fn overview_endpoint_returns_aggregated_counts_and_recent_history() {
    let (state, _dir) = test_state();
    let sb = SoundboardRepository::new(state.db.clone());
    let sound = sb
        .insert_sound(&NewSound {
            name: "Buzina".to_owned(),
            original_filename: "buzina.mp3".to_owned(),
            stored_filename: "buzina.opus".to_owned(),
            file_path: "sounds/buzina.opus".to_owned(),
            mime_type: "audio/ogg".to_owned(),
            size_bytes: 2048,
            duration_ms: 1200,
            volume: 100,
        })
        .expect("sound");
    sb.insert_command(&NewCommand {
        name: "buzina".to_owned(),
        trigger: "!buzina".to_owned(),
        sound_id: sound.id,
        description: "Toca buzina".to_owned(),
        cooldown_seconds: 2,
        enabled: 1,
        permission: "everyone".to_owned(),
    })
    .expect("command");

    let history = HistoryRepository::new(state.db.clone());
    for i in 0..12 {
        history
            .record(&NewHistoryEntry {
                category: HistoryCategory::Sound,
                action: "sound.play".to_owned(),
                status: HistoryStatus::Completed,
                title: format!("Clip {i}"),
                resource_id: Some(sound.id.to_string()),
                queue_item_id: None,
                correlation_id: None,
                requested_by: "admin".to_owned(),
                requested_name: Some("Admin".to_owned()),
                source: HistorySource::Web,
                target_adapter: MediaTarget::TeamSpeak,
                channel_id: None,
                provider: Some("soundboard".to_owned()),
                error_message: None,
                metadata: HistoryMetadata::Sound {
                    sound_id: Some(sound.id),
                    sound_name: Some("Buzina".to_owned()),
                    command_id: None,
                    command_name: None,
                    duration_ms: Some(1200),
                },
            })
            .expect("history");
    }

    let db = state.db.clone();
    let app = build_router(state);
    let cookie = login(&app).await;

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/overview")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .expect("req");
    let resp = app.oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&resp.into_body().collect().await.expect("body").to_bytes())
            .expect("json");

    assert_eq!(body["counts"]["sounds"], 1);
    assert_eq!(body["counts"]["commands"], 1);
    assert_eq!(body["recentHistory"].as_array().map(Vec::len), Some(8));
    assert!(body["bot"].is_object());
    assert!(body["autoChannel"].is_object());
    assert!(body["video"].is_object());

    let metrics = db.metrics();
    assert_eq!(metrics.reader_pool_size, 4);
    assert!(metrics.read_operations_total >= 2);
}

#[tokio::test]
async fn queue_kind_and_target_filtering_preserve_isolation() {
    use soundbot_server::infrastructure::repositories::queue::{
        MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
    };

    let (state, _dir) = test_state();
    let repo = MediaQueueRepository::new(state.db.clone());
    let req_ctx = || MediaQueueRequestContext {
        requested_by: "admin".to_owned(),
        requested_name: Some("Admin".to_owned()),
        source: "web".to_owned(),
        command_name: None,
        command_id: None,
        channel_id: None,
        correlation_id: None,
    };

    for (id, kind, target) in [
        (
            "11111111-1111-4111-8111-111111111111",
            "music",
            MediaTarget::TeamSpeak,
        ),
        (
            "22222222-2222-4222-8222-222222222222",
            "video",
            MediaTarget::TeamSpeak,
        ),
        (
            "33333333-3333-4333-8333-333333333333",
            "video",
            MediaTarget::Discord,
        ),
    ] {
        repo.add(
            &MediaQueueRecord {
                id: id.to_owned(),
                kind: kind.to_owned(),
                target_adapter: target,
                resource_id: Some(id.to_owned()),
                provider: Some("local".to_owned()),
                payload: json!({ "id": id, "title": format!("{kind}-{id}"), "provider": "local" }),
                request: req_ctx(),
            },
            false,
            MAX_UNIFIED_QUEUE_SIZE,
        )
        .expect("enqueue");
    }

    let app = build_router(state);
    let cookie = login(&app).await;

    // Filter kind=video & target=discord returns only Discord video
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/queue?kind=video&target=discord")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&resp.into_body().collect().await.expect("body").to_bytes())
            .expect("json");
    assert_eq!(body["meta"]["total"], 1);
    assert_eq!(
        body["data"][0]["id"],
        "33333333-3333-4333-8333-333333333333"
    );

    // Invalid kind returns 400
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/queue?kind=invalid")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // Clear only TeamSpeak videos; TeamSpeak music and Discord video must survive
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/api/queue?kind=video&target=teamspeak")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/queue")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .expect("req");
    let resp = app.oneshot(req).await.expect("resp");
    let remaining: Value =
        serde_json::from_slice(&resp.into_body().collect().await.expect("body").to_bytes())
            .expect("json");
    assert_eq!(remaining["meta"]["total"], 2);
}

#[tokio::test]
async fn deprecated_queue_and_history_aliases_emit_rfc8594_headers_while_canonical_do_not() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login(&app).await;

    for (uri, expected_successor) in [
        (
            "/api/playback/queue",
            "</api/queue>; rel=\"successor-version\"",
        ),
        (
            "/api/videos/queue",
            "</api/queue>; rel=\"successor-version\"",
        ),
        (
            "/api/music/history",
            "</api/history?kind=music>; rel=\"successor-version\"",
        ),
        (
            "/api/videos/history",
            "</api/history?kind=video>; rel=\"successor-version\"",
        ),
        (
            "/api/voice-triggers/history",
            "</api/history?kind=voice>; rel=\"successor-version\"",
        ),
    ] {
        let req = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .expect("req");
        let resp = app.clone().oneshot(req).await.expect("resp");
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "legacy alias {uri} must remain functional"
        );
        assert_eq!(
            resp.headers()
                .get("deprecation")
                .and_then(|v| v.to_str().ok()),
            Some("true"),
            "missing Deprecation header on {uri}"
        );
        assert_eq!(
            resp.headers()
                .get(header::LINK)
                .and_then(|v| v.to_str().ok()),
            Some(expected_successor),
            "wrong successor Link header on {uri}"
        );
    }

    for canonical in ["/api/queue", "/api/history", "/api/overview"] {
        let req = Request::builder()
            .method(Method::GET)
            .uri(canonical)
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .expect("req");
        let resp = app.clone().oneshot(req).await.expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            resp.headers().get("deprecation").is_none(),
            "canonical route {canonical} must not emit Deprecation header"
        );
    }
}

#[tokio::test]
async fn ws_rejects_unauthenticated_upgrade_with_401() {
    let (state, _dir) = test_state();
    let app = build_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::CONNECTION, "upgrade")
        .header(header::UPGRADE, "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .body(Body::empty())
        .expect("req");
    let resp = app.oneshot(req).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn ws_hub_sequencing_replay_and_topic_authorization_work() {
    let hub = WsHub::new(64);
    let epoch = hub.epoch().to_owned();
    let b1 = hub.publish("bot.status", json!({ "connected": true }));
    let v1 = hub.publish("voice_triggers.diagnostic", json!({ "code": "ok" }));
    let b2 = hub.publish("sound.created", json!({ "id": 1 }));
    let b3 = hub.publish("command.created", json!({ "id": 2 }));
    let progress = hub.publish("playback.progress", json!({ "progressMs": 1000 }));
    let p1 = hub.publish("playback.started", json!({ "title": "Track" }));

    // Per-topic contiguous sequencing: Voice events do NOT create gaps in Bot!
    assert_eq!(b1.seq, 1);
    assert_eq!(b2.seq, 2);
    assert_eq!(b3.seq, 3);
    assert_eq!(v1.seq, 1);
    assert_eq!(b1.topic, WsTopic::Bot);
    assert_eq!(v1.topic, WsTopic::Voice);

    // Ephemeral progress ticks are unsequenced (seq=0) and do not advance Playback seq!
    assert_eq!(progress.seq, 0);
    assert_eq!(p1.seq, 1);

    match hub.replay_topic_since(WsTopic::Bot, 1, Some(&epoch)) {
        ReplayResult::Events(events) => {
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].seq, 2);
            assert_eq!(events[1].seq, 3);
        }
        ReplayResult::SnapshotRequired => panic!("expected replay events"),
    }

    assert!(matches!(
        hub.replay_topic_since(WsTopic::Bot, 1, Some("different-epoch")),
        ReplayResult::SnapshotRequired
    ));

    assert!(WsTopic::Voice.is_authorized_for_role("admin"));
    assert!(!WsTopic::Voice.is_authorized_for_role("user"));
    assert!(WsTopic::Playback.is_authorized_for_role("user"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_hub_concurrent_publishers_preserve_strict_broadcast_and_replay_order() {
    use std::sync::Arc;
    use tokio::sync::Barrier;

    let hub = WsHub::new(256);
    let epoch = hub.epoch().to_owned();
    let mut rx = hub.subscribe();
    let barrier = Arc::new(Barrier::new(8));

    let mut handles = Vec::new();
    for worker in 0..8usize {
        let h = hub.clone();
        let b = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            b.wait().await;
            for idx in 0..10usize {
                let _ = h.publish("queue.updated", json!({ "worker": worker, "idx": idx }));
            }
        }));
    }
    for h in handles {
        h.await.expect("join");
    }

    let mut observed = Vec::with_capacity(80);
    while let Ok(env) = rx.try_recv() {
        observed.push((env.seq, env.payload));
    }
    assert_eq!(observed.len(), 80);

    let replayed = match hub.replay_topic_since(WsTopic::Queue, 0, Some(&epoch)) {
        ReplayResult::Events(events) => events
            .into_iter()
            .map(|e| (e.seq, e.payload))
            .collect::<Vec<_>>(),
        ReplayResult::SnapshotRequired => {
            panic!("expected all 80 events in 128-slot replay buffer")
        }
    };
    assert_eq!(replayed.len(), 80);

    // Every consumer must observe strictly contiguous 1..=80 in exact 1:1 order with replay!
    for (i, ((obs_seq, obs_payload), (rep_seq, rep_payload))) in
        observed.iter().zip(replayed.iter()).enumerate()
    {
        let expected_seq = (i + 1) as u64;
        assert_eq!(*obs_seq, expected_seq);
        assert_eq!(*rep_seq, expected_seq);
        assert_eq!(obs_payload, rep_payload);
    }
}

#[test]
fn ws_subscribe_floor_never_drops_events_published_during_snapshot() {
    use std::collections::HashSet;

    let hub = WsHub::new(64);
    let _ = hub.publish("bot.status", json!({ "phase": "before" }));
    let mut rx = hub.subscribe();

    // Capture floor BEFORE snapshot generation
    let added = HashSet::from([WsTopic::Bot]);
    let added_seqs = hub.topic_seqs_for(&added);
    assert_eq!(added_seqs.get(&WsTopic::Bot), Some(&1));

    // Concurrent event published while snapshot is being serialized/transmitted
    let mid_snapshot = hub.publish("sound.created", json!({ "id": 99 }));
    assert_eq!(mid_snapshot.seq, 2);

    // Consumer receives mid_snapshot with seq 2 > floor 1, so it is NEVER dropped
    let received = rx.try_recv().expect("mid-snapshot event");
    assert_eq!(received.seq, 2);
    assert!(received.seq > added_seqs[&WsTopic::Bot]);
}

#[test]
fn nginx_configs_enforce_cache_policies_and_activity_isolation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../web");
    let private_conf = std::fs::read_to_string(root.join("nginx.conf")).expect("nginx.conf");
    let activity_conf =
        std::fs::read_to_string(root.join("nginx-activity.conf")).expect("nginx-activity.conf");

    // Private panel cache, ^~ API precedence, 404 no-store, and route preservation
    assert!(private_conf.contains("location = /version.json"));
    assert!(private_conf.contains("location = /index.html"));
    assert!(private_conf.contains("location @no_cache_404"));
    assert!(private_conf.contains("error_page 404 = @no_cache_404;"));
    assert!(private_conf.contains("location ^~ /api/ {"));
    assert!(private_conf.contains("location ^~ /api/voice-triggers/ {"));
    assert!(private_conf.contains("location ^~ /ws {"));
    assert!(private_conf.contains("Cache-Control \"no-cache, no-store, must-revalidate\" always;"));
    assert!(private_conf.contains("Cache-Control \"public, max-age=31536000, immutable\";"));
    assert!(!private_conf.contains("immutable\" always"));
    assert!(private_conf.contains("location = /api/voice-triggers {"));
    assert!(private_conf.contains("client_max_body_size 2049m;"));

    // Activity strict isolation & cache preservation
    assert!(activity_conf.contains("location / {\n        return 404;\n    }"));
    assert!(activity_conf.contains("location = /version.json"));
    assert!(activity_conf.contains("location @no_cache_404"));
    assert!(activity_conf.contains("error_page 404 = @no_cache_404;"));
    assert!(activity_conf.contains("Cache-Control \"public, max-age=31536000, immutable\";"));
    assert!(!activity_conf.contains("immutable\" always"));
    for allowed in [
        "location = /api/activity/config",
        "location = /api/activity/token",
        "location = /api/activity/refresh",
        "location = /api/activity/revoke",
        "location = /api/activity/session",
        "location = /api/activity/stream",
    ] {
        assert!(activity_conf.contains(allowed), "missing {allowed}");
    }
    assert!(!activity_conf.contains("location /api/ {"));
    assert!(!activity_conf.contains("location ^~ /api/ {"));
    assert!(!activity_conf.contains("location /ws"));
    assert!(!activity_conf.contains("location /docs"));
}
