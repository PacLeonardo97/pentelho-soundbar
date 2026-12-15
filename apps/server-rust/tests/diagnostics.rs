use std::collections::HashMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::infrastructure::db::Database;
use tower::ServiceExt;

fn test_app_with_state() -> (axum::Router, AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::new();
    vars.insert("NODE_ENV".to_owned(), "test".to_owned());
    vars.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    vars.insert("ADMIN_PASSWORD".to_owned(), "secret123".to_owned());
    vars.insert("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned());

    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let state = AppState::new(env, db).expect("state");
    let router = build_router(state.clone());
    (router, state, dir)
}

async fn login_cookie(app: &axum::Router) -> String {
    let res = app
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
                    .expect("json"),
                ))
                .expect("req"),
        )
        .await
        .expect("login");
    assert_eq!(res.status(), StatusCode::OK);
    let raw_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .expect("set-cookie")
        .to_str()
        .expect("cookie str");
    raw_cookie.split(';').next().expect("sid cookie").to_owned()
}

#[tokio::test]
async fn diagnostics_requires_auth_and_propagates_correlation_id() {
    let (app, _state, _dir) = test_app_with_state();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics")
                .header("x-correlation-id", "diag-corr-42")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("unauth");
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        res.headers()
            .get("x-correlation-id")
            .and_then(|v| v.to_str().ok()),
        Some("diag-corr-42")
    );
}

#[tokio::test]
async fn diagnostics_snapshot_exposes_honest_metrics_and_subsystems() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("diagnostics");
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().contains_key("x-correlation-id"));

    let body: Value =
        serde_json::from_slice(&res.into_body().collect().await.expect("body").to_bytes())
            .expect("json");

    assert_eq!(body["system"]["uptimeSeconds"]["source"], "measured");
    assert!(body["system"]["uptimeSeconds"]["value"].is_u64());
    assert!(body["http"]["totalRequests"].as_u64().unwrap_or(0) >= 1);

    let subsystems = body["subsystems"].as_array().expect("subsystems array");
    let ids: Vec<&str> = subsystems.iter().filter_map(|s| s["id"].as_str()).collect();
    for expected in [
        "sqlite",
        "teamspeak",
        "streamforge_audio",
        "video_streaming",
        "torrent",
        "queue",
        "http",
        "websocket",
        "voice_engine",
    ] {
        assert!(
            ids.contains(&expected),
            "missing subsystem '{expected}' in {ids:?}"
        );
    }

    // Verify workers include at least the main server and read-only Whisper worker entry.
    let workers = body["workers"].as_array().expect("workers");
    assert!(workers.iter().any(|w| w["id"] == "main-server"));
    assert!(workers.iter().any(|w| w["id"] == "whisper-worker"));

    // Verify subsystem status of SQLite is healthy in-memory.
    let sqlite = subsystems
        .iter()
        .find(|s| s["id"] == "sqlite")
        .expect("sqlite");
    assert_eq!(sqlite["status"], "healthy");
    assert!(state.db.is_ready());
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn diagnostics_logs_export_prometheus_and_otel_endpoints_work_and_redact_secrets() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    state.diagnostics.record_log(
        "WARN",
        "teamspeak",
        Some("corr-secret-test".to_owned()),
        "Auth failed with Bearer super-secret-token-999",
        Some(json!({ "apiKey": "sk-top-secret", "detail": "ok" })),
    );

    // 1. Filtered logs
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics/logs?level=WARN&category=teamspeak&q=corr-secret-test")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("logs");
    assert_eq!(res.status(), StatusCode::OK);
    let logs_body: Value =
        serde_json::from_slice(&res.into_body().collect().await.expect("body").to_bytes())
            .expect("json");
    let entries = logs_body["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1);
    let msg = entries[0]["message"].as_str().expect("msg");
    assert!(!msg.contains("super-secret-token-999"));
    assert!(msg.contains("[REDACTED]"));
    assert_eq!(entries[0]["metadata"]["apiKey"], "[REDACTED]");
    assert_eq!(entries[0]["metadata"]["detail"], "ok");

    // 2. History endpoint
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics/history?limit=10")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("history");
    assert_eq!(res.status(), StatusCode::OK);
    let hist_body: Value =
        serde_json::from_slice(&res.into_body().collect().await.expect("body").to_bytes())
            .expect("json");
    assert!(hist_body["points"].is_array());
    assert_eq!(hist_body["retentionCap"], 120);

    // 3. Sanitized export endpoint
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics/export")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("export");
    assert_eq!(res.status(), StatusCode::OK);
    let disp = res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(disp.contains("attachment"));
    let export_raw = res.into_body().collect().await.expect("body").to_bytes();
    let export_text = String::from_utf8_lossy(&export_raw);
    assert!(!export_text.contains("super-secret-token-999"));
    assert!(!export_text.contains("sk-top-secret"));
    let export_json: Value = serde_json::from_slice(&export_raw).expect("export json");
    assert_eq!(export_json["sanitized"], true);

    // 4. Prometheus exposition endpoint
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics/metrics")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("prometheus");
    assert_eq!(res.status(), StatusCode::OK);
    let ct = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(ct.contains("text/plain"));
    let prom_text = String::from_utf8(
        res.into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes()
            .to_vec(),
    )
    .expect("utf8");
    assert!(prom_text.contains("soundbot_build_info"));
    assert!(prom_text.contains("soundbot_http_requests_total"));
    assert!(prom_text.contains("soundbot_subsystem_health{subsystem=\"sqlite\""));

    // 5. OpenTelemetry OTLP/JSON endpoint
    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/diagnostics/otel")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("otel");
    assert_eq!(res.status(), StatusCode::OK);
    let otel_json: Value =
        serde_json::from_slice(&res.into_body().collect().await.expect("body").to_bytes())
            .expect("otel json");
    let metrics = otel_json["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
        .as_array()
        .expect("otel metrics");
    assert!(
        metrics
            .iter()
            .any(|m| m["name"] == "soundbot.http.requests.total")
    );
}
