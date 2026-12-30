use std::collections::HashMap;
use std::time::Instant;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::history::{
    HistoryCategory, HistoryMetadata, HistorySource, HistoryStatus, MediaTarget, NewHistoryEntry,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::history::HistoryRepository;
use soundbot_server::infrastructure::repositories::queue::{
    MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
};
use soundbot_server::infrastructure::repositories::soundboard::{
    NewCommand, NewSound, SoundboardRepository,
};
use tower::ServiceExt;
use uuid::Uuid;

#[allow(clippy::too_many_lines)]
fn seeded_state() -> (AppState, tempfile::TempDir) {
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
    let db_path = dir.path().join("bench.sqlite");
    let db = Database::open(&db_path).expect("sqlite db");

    let sb = SoundboardRepository::new(db.clone());
    for i in 0..100i64 {
        let sound = sb
            .insert_sound(&NewSound {
                name: format!("Sound Effect #{i:03} — Ambient Clip"),
                original_filename: format!("sound_{i:03}.mp3"),
                stored_filename: format!("sound_{i:03}.opus"),
                file_path: format!("sounds/sound_{i:03}.opus"),
                mime_type: "audio/ogg".to_owned(),
                size_bytes: 64_000 + i * 1024,
                duration_ms: 3500,
                volume: 100,
            })
            .expect("seed sound");
        if i < 40 {
            sb.insert_command(&NewCommand {
                name: format!("sfx{i:02}"),
                trigger: format!("!sfx{i:02}"),
                sound_id: sound.id,
                description: format!("Trigger command {i:02} for benchmark"),
                cooldown_seconds: 2,
                enabled: 1,
                permission: "everyone".to_owned(),
            })
            .expect("seed command");
        }
    }

    let history = HistoryRepository::new(db.clone());
    for i in 0..200 {
        history
            .record(&NewHistoryEntry {
                category: HistoryCategory::Sound,
                action: "sound.play".to_owned(),
                status: HistoryStatus::Completed,
                title: format!("Played Sound #{i:03}"),
                resource_id: Some(format!("{}", (i % 100) + 1)),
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
                    sound_id: Some((i % 100) + 1),
                    sound_name: Some(format!("Sound Effect #{:03}", i % 100)),
                    command_id: None,
                    command_name: None,
                    duration_ms: Some(3500),
                },
            })
            .expect("seed history");
    }

    let queue = MediaQueueRepository::new(db.clone());
    for i in 0..25 {
        queue
            .add(
                &MediaQueueRecord {
                    id: Uuid::now_v7().to_string(),
                    kind: "music".to_owned(),
                    target_adapter: MediaTarget::TeamSpeak,
                    resource_id: Some(format!("track-{i:02}")),
                    provider: Some("youtube".to_owned()),
                    payload: json!({
                        "title": format!("Track #{i:02} — Synthwave Radio"),
                        "artist": "Benchmark Artist",
                        "url": format!("https://example.invalid/track/{i}"),
                        "durationMs": 210_000,
                    }),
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
            .expect("seed queue");
    }

    let state = AppState::new(env, db).expect("app state");
    (state, dir)
}

async fn get_bytes(app: &axum::Router, uri: &str, cookie: &str) -> (StatusCode, usize) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    (status, bytes.len())
}

async fn login(app: &axum::Router) -> String {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "username": "admin", "password": "secret123" }).to_string(),
        ))
        .expect("login req");
    let resp = app.clone().oneshot(req).await.expect("login resp");
    assert_eq!(resp.status(), StatusCode::OK);
    resp.headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or(s).to_owned())
        .expect("sid cookie")
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[tokio::test]
#[ignore = "manual benchmark run"]
async fn benchmark_overview_legacy_10_requests() {
    let (state, _dir) = seeded_state();
    let app = build_router(state);
    let cookie = login(&app).await;

    let legacy_uris = [
        "/api/bot/status",
        "/api/sounds",
        "/api/commands",
        "/api/teamspeak/users",
        "/api/teamspeak/channels",
        "/api/playback/status",
        "/api/videos/player",
        "/api/history?page=1&limit=8",
        "/api/auto-channel/status",
        "/api/queue?page=1&limit=100",
    ];

    for uri in legacy_uris {
        let (status, _) = get_bytes(&app, uri, &cookie).await;
        assert_eq!(status, StatusCode::OK, "failed {uri}");
    }

    let iterations = 30;
    let mut latencies_ms = Vec::with_capacity(iterations);
    let mut total_bytes_per_load = 0usize;

    for iter in 0..iterations {
        let started = Instant::now();
        let mut iter_bytes = 0usize;
        let mut handles = Vec::with_capacity(legacy_uris.len());
        for uri in legacy_uris {
            let router = app.clone();
            let c = cookie.clone();
            handles.push(tokio::spawn(
                async move { get_bytes(&router, uri, &c).await },
            ));
        }
        for handle in handles {
            let (status, bytes) = handle.await.expect("join");
            assert_eq!(status, StatusCode::OK);
            iter_bytes += bytes;
        }
        latencies_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        if iter == 0 {
            total_bytes_per_load = iter_bytes;
        }
    }

    latencies_ms.sort_by(f64::total_cmp);
    println!(
        "[BENCH][LEGACY_OVERVIEW] requests={} payload_bytes={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3}",
        legacy_uris.len(),
        total_bytes_per_load,
        percentile(&latencies_ms, 0.50),
        percentile(&latencies_ms, 0.95),
        percentile(&latencies_ms, 0.99),
    );
}

#[tokio::test]
#[ignore = "manual benchmark run"]
async fn benchmark_overview_modern_2_requests_and_concurrency() {
    let (state, _dir) = seeded_state();
    let db = state.db.clone();
    let app = build_router(state);
    let cookie = login(&app).await;

    let modern_uris = ["/api/overview", "/api/queue?page=1&limit=20"];

    for uri in modern_uris {
        let (status, _) = get_bytes(&app, uri, &cookie).await;
        assert_eq!(status, StatusCode::OK, "failed {uri}");
    }

    let before_metrics = db.metrics();
    let iterations = 30;
    let mut latencies_ms = Vec::with_capacity(iterations);
    let mut total_bytes_per_load = 0usize;

    for iter in 0..iterations {
        let started = Instant::now();
        let mut iter_bytes = 0usize;
        let mut handles = Vec::with_capacity(modern_uris.len());
        for uri in modern_uris {
            let router = app.clone();
            let c = cookie.clone();
            handles.push(tokio::spawn(
                async move { get_bytes(&router, uri, &c).await },
            ));
        }
        for handle in handles {
            let (status, bytes) = handle.await.expect("join");
            assert_eq!(status, StatusCode::OK);
            iter_bytes += bytes;
        }
        latencies_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        if iter == 0 {
            total_bytes_per_load = iter_bytes;
        }
    }

    let after_metrics = db.metrics();
    latencies_ms.sort_by(f64::total_cmp);
    #[allow(clippy::cast_precision_loss)]
    let sql_per_load = (after_metrics.sql_queries_total - before_metrics.sql_queries_total) as f64
        / iterations as f64;
    let contentions =
        after_metrics.mutex_contentions_total - before_metrics.mutex_contentions_total;
    let wait_ms = after_metrics.mutex_wait_ms_total - before_metrics.mutex_wait_ms_total;
    let hold_ms = after_metrics.mutex_hold_ms_total - before_metrics.mutex_hold_ms_total;

    println!(
        "[BENCH][MODERN_OVERVIEW] requests={} payload_bytes={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} sql_per_load={:.1} reader_pool={} mutex_contentions={} mutex_wait_ms={:.3} mutex_hold_ms={:.3}",
        modern_uris.len(),
        total_bytes_per_load,
        percentile(&latencies_ms, 0.50),
        percentile(&latencies_ms, 0.95),
        percentile(&latencies_ms, 0.99),
        sql_per_load,
        after_metrics.reader_pool_size,
        contentions,
        wait_ms,
        hold_ms,
    );
}
