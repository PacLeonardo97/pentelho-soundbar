//! Integration tests for single-service Host Administration, Docker-only runtime guard,
//! container allowlist & self-shutdown protection, n8n DNS Sync webhook contract,
//! SQLite audit/panel persistence, and admin-only Web API.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::host_admin::HostAdminService;
use soundbot_server::domain::host_admin::audit::{load_panel_message, save_panel_message};
use soundbot_server::domain::host_admin::config::HostAdminConfig;
use soundbot_server::domain::host_admin::dns::{
    DnsSyncResultKind, execute_n8n_dns_sync, validate_n8n_webhook_config,
};
use soundbot_server::host_agent::contracts::ContainerAction;
use soundbot_server::infrastructure::db::Database;
use tower::ServiceExt;

#[tokio::test]
async fn blocks_only_docker_operations_when_not_running_in_docker() {
    let db = Database::open_in_memory().expect("db");
    let cfg = HostAdminConfig {
        enabled: true,
        running_in_docker: false,
        allowed_containers: HashSet::from(["n8n".to_owned()]),
        ..HostAdminConfig::default()
    };
    let svc = HostAdminService::new(db, cfg);
    assert!(svc.is_enabled());

    // Non-Docker operations continue working normally on macOS / non-container hosts.
    let status = svc.status().await.expect("status works outside docker");
    assert!(!status.docker_available);
    assert!(svc.network().await.is_ok());

    // Docker-specific operations return a clear explanation when outside a Docker container.
    let err_containers = svc
        .containers()
        .await
        .expect_err("containers must require docker");
    assert!(err_containers.contains("Acesso ao Docker indisponível"));
    assert!(svc.container_logs("n8n", 30).await.is_err());
    assert!(
        svc.control_container(
            "n8n",
            ContainerAction::Restart,
            "admin",
            "discord",
            Some("123"),
            "req-1".to_owned(),
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn enforces_container_allowlist_and_self_shutdown_guard_in_docker_mode() {
    let db = Database::open_in_memory().expect("db");
    let cfg = HostAdminConfig {
        enabled: true,
        running_in_docker: true,
        allowed_containers: HashSet::from([
            "n8n".to_owned(),
            "teamspeak-soundbot-server".to_owned(),
        ]),
        ..HostAdminConfig::default()
    };
    let svc = HostAdminService::new(db, cfg);

    // 1. Disallowed container is rejected.
    let err = svc
        .control_container(
            "unlisted-app",
            ContainerAction::Restart,
            "admin",
            "web",
            None,
            "req-disallowed".to_owned(),
        )
        .await
        .expect_err("disallowed");
    assert!(err.contains("não está na lista"));

    // 2. Protected controller container refuses stop/restart even when in allowlist.
    let err_stop = svc
        .control_container(
            "teamspeak-soundbot-server",
            ContainerAction::Stop,
            "admin",
            "web",
            None,
            "req-protected".to_owned(),
        )
        .await
        .expect_err("protected");
    assert!(err_stop.contains("protegido"));

    // 3. Arbitrary disk path is rejected.
    let err_disk = svc.disk(Some("/etc/passwd")).await.expect_err("bad path");
    assert!(err_disk.contains("Apenas"));

    // 4. Both blocked attempts were recorded in SQLite audit log.
    let audit = svc.recent_audit(10);
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].request_id, "req-protected");
    assert_eq!(audit[1].request_id, "req-disallowed");
}

#[tokio::test]
async fn n8n_dns_sync_sends_header_auth_and_validates_contract() {
    let secret = "n8n-shared-secret-token-for-testing-123456";
    let received_header = Arc::new(tokio::sync::Mutex::new(None::<String>));
    let header_sink = Arc::clone(&received_header);

    let mock_n8n = Router::new().route(
        "/webhook/test-dns-sync",
        post(
            move |headers: axum::http::HeaderMap, Json(body): Json<serde_json::Value>| {
                let sink = Arc::clone(&header_sink);
                async move {
                    let tok = headers
                        .get("X-Discord-Controller-Token")
                        .and_then(|v| v.to_str().ok())
                        .map(ToOwned::to_owned);
                    *sink.lock().await = tok;
                    assert_eq!(body["source"], "discord-controller");
                    assert!(body["requestId"].as_str().is_some_and(|s| !s.is_empty()));
                    Json(serde_json::json!({
                        "success": true,
                        "updated": true,
                        "message": "Registro AAAA atualizado com sucesso.",
                        "ipv6": "2001:db8::42"
                    }))
                }
            },
        ),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_n8n).await;
    });

    let url = format!("http://{addr}/webhook/test-dns-sync");
    let cfg = validate_n8n_webhook_config(Some(&url), Some(secret), 30).expect("valid cfg");
    let outcome = execute_n8n_dns_sync(&cfg).await;
    assert_eq!(outcome.kind, DnsSyncResultKind::Success);
    assert_eq!(outcome.updated, Some(true));
    assert_eq!(outcome.ipv6.as_deref(), Some("2001:db8::42"));
    assert_eq!(received_header.lock().await.as_deref(), Some(secret));

    server.abort();
}

#[tokio::test]
async fn sqlite_persists_panel_state_and_audit_log() {
    let db = Database::open_in_memory().expect("db");
    save_panel_message(
        &db,
        "123456789012345678",
        "987654321098765432",
        "555555555555555555",
    )
    .expect("save panel");
    let loaded = load_panel_message(&db, "123456789012345678")
        .expect("load panel")
        .expect("panel exists");
    assert_eq!(loaded.message_id, "987654321098765432");
    assert_eq!(loaded.bot_user_id, "555555555555555555");
}

#[tokio::test]
async fn web_host_admin_routes_require_auth_and_explicit_confirmation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut env_map = HashMap::new();
    env_map.insert("NODE_ENV".to_owned(), "test".to_owned());
    env_map.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    env_map.insert("ADMIN_PASSWORD".to_owned(), "test-password".to_owned());
    env_map.insert("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned());
    let env = Environment::from_map(&env_map, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let state = AppState::new(env, db).expect("state");
    let app = build_router(state);

    // 1. Unauthenticated access returns 401.
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/host-admin/overview")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Login as admin to get session cookie.
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"test-password"}"#,
                ))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(login_res.status(), StatusCode::OK);
    let cookie = login_res
        .headers()
        .get("set-cookie")
        .expect("cookie")
        .to_str()
        .expect("str")
        .split(';')
        .next()
        .expect("sid")
        .to_owned();

    // 3. Authenticated admin gets 200 overview (disabled by default).
    let overview_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/host-admin/overview")
                .header("cookie", &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(overview_res.status(), StatusCode::OK);
    let body_bytes = overview_res
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let overview: serde_json::Value = serde_json::from_slice(&body_bytes).expect("json");
    assert_eq!(overview["enabled"], false);

    // 4. Container control without confirmed=true returns 400.
    let unconfirmed = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/host-admin/containers/n8n/control")
                .header("cookie", &cookie)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"action":"restart","confirmed":false}"#))
                .expect("req"),
        )
        .await
        .expect("resp");
    assert_eq!(unconfirmed.status(), StatusCode::BAD_REQUEST);
}
