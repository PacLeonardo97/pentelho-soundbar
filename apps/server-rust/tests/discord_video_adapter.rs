use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::discord::DiscordActivityConfig;
use soundbot_server::config::env::Environment;
use soundbot_server::domain::history::MediaTarget;
use soundbot_server::domain::media::VideoSessionInfo;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::discord::activity_auth::{
    ActivityViewerClaims, sign_viewer_token, unix_now_secs,
};
use soundbot_server::infrastructure::media::webm_stream::LiveWebmStream;
use soundbot_server::infrastructure::media::webrtc_publisher::{IceConfig, WebRtcPublisher};
use soundbot_server::infrastructure::repositories::discord::record_guild;
use soundbot_server::infrastructure::repositories::queue::{
    MediaQueueRecord, MediaQueueRequestContext,
};
use tower::ServiceExt;

fn build_test_state(extra: &[(&str, &str)]) -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::from([
        ("NODE_ENV".to_owned(), "test".to_owned()),
        ("ADMIN_USERNAME".to_owned(), "admin".to_owned()),
        ("ADMIN_PASSWORD".to_owned(), "secret123".to_owned()),
        ("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned()),
    ]);
    for (k, v) in extra {
        vars.insert((*k).to_owned(), (*v).to_owned());
    }
    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let state = AppState::new(env, db).expect("state");
    (dir, state)
}

#[test]
fn video_adapter_factory_selects_web_teamspeak_and_discord_symmetrically() {
    let (_dir, state) = build_test_state(&[]);
    let targets = state.media_video.registered_targets();
    assert!(targets.contains(&MediaTarget::Web));
    assert!(targets.contains(&MediaTarget::TeamSpeak));
    assert!(targets.contains(&MediaTarget::Discord));

    for (target, expected_name) in [
        (MediaTarget::Web, "web"),
        (MediaTarget::TeamSpeak, "teamspeak"),
        (MediaTarget::Discord, "discord"),
    ] {
        let adapter = state
            .media_video
            .select_adapter(target)
            .expect("adapter registered in unified factory");
        assert_eq!(adapter.target(), target);
        assert_eq!(adapter.name(), expected_name);
    }
}

#[test]
fn discord_activity_config_is_disabled_by_default_and_redacts_secret() {
    let empty = HashMap::new();
    assert!(DiscordActivityConfig::from_env(&empty).is_none());

    let missing_secret = HashMap::from([
        ("DISCORD_ACTIVITY_ENABLED".to_owned(), "true".to_owned()),
        (
            "DISCORD_ACTIVITY_CLIENT_ID".to_owned(),
            "123456789012345678".to_owned(),
        ),
    ]);
    assert!(DiscordActivityConfig::from_env(&missing_secret).is_none());

    let valid = HashMap::from([
        ("DISCORD_ACTIVITY_ENABLED".to_owned(), "true".to_owned()),
        (
            "DISCORD_ACTIVITY_CLIENT_ID".to_owned(),
            "123456789012345678".to_owned(),
        ),
        (
            "DISCORD_ACTIVITY_CLIENT_SECRET".to_owned(),
            "super-secret-oauth-value".to_owned(),
        ),
    ]);
    let cfg = DiscordActivityConfig::from_env(&valid).expect("enabled config");
    assert_eq!(cfg.client_id(), "123456789012345678");
    assert!(!format!("{cfg:?}").contains("super-secret-oauth-value"));
}

#[tokio::test]
async fn video_queue_advancement_isolates_discord_and_teamspeak_queues() {
    let (_dir, state) = build_test_state(&[]);
    for (id, title, target) in [
        (
            "00000000-0000-7000-8000-000000000011",
            "TS Video",
            MediaTarget::TeamSpeak,
        ),
        (
            "00000000-0000-7000-8000-000000000012",
            "Discord Video",
            MediaTarget::Discord,
        ),
    ] {
        state
            .queue
            .enqueue(
                &state,
                &MediaQueueRecord {
                    id: id.to_owned(),
                    kind: "video".to_owned(),
                    target_adapter: target,
                    resource_id: Some(id.to_owned()),
                    provider: Some("local".to_owned()),
                    payload: json!({ "id": id, "title": title, "provider": "local" }),
                    request: MediaQueueRequestContext {
                        requested_by: "web".to_owned(),
                        requested_name: Some("admin".to_owned()),
                        source: "web".to_owned(),
                        command_name: None,
                        command_id: None,
                        channel_id: None,
                        correlation_id: None,
                    },
                },
                false,
            )
            .expect("enqueue");
    }

    let next_discord = state
        .queue
        .dequeue_video_for(Some(MediaTarget::Discord))
        .expect("dequeue discord")
        .expect("discord item");
    assert_eq!(next_discord.target_adapter, MediaTarget::Discord);
    assert_eq!(next_discord.payload["title"], "Discord Video");

    // Discord queue is now empty, while TeamSpeak queue remains untouched.
    assert!(
        state
            .queue
            .dequeue_video_for(Some(MediaTarget::Discord))
            .expect("second discord dequeue")
            .is_none()
    );
    let next_ts = state
        .queue
        .dequeue_video_for(Some(MediaTarget::TeamSpeak))
        .expect("dequeue ts")
        .expect("ts item still queued");
    assert_eq!(next_ts.target_adapter, MediaTarget::TeamSpeak);
    assert_eq!(next_ts.payload["title"], "TS Video");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn activity_routes_enforce_opt_in_scoped_auth_stream_delivery_and_admin_isolation() {
    // 1. Disabled by default: config reports disabled, session/stream return 503.
    let (_dir_off, state_off) = build_test_state(&[]);
    let app_off = build_router(state_off);
    let res = app_off
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let cfg_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(cfg_json["enabled"], false);
    assert!(cfg_json.get("clientId").is_none());

    let res_session_off = app_off
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_session_off.status(), StatusCode::SERVICE_UNAVAILABLE);

    // 2. Enabled: verify scoped viewer token, guild authorization, live WebM stream, and admin isolation.
    let (_dir, state) = build_test_state(&[
        ("DISCORD_ACTIVITY_ENABLED", "true"),
        ("DISCORD_ACTIVITY_CLIENT_ID", "111222333444555666"),
        ("DISCORD_ACTIVITY_CLIENT_SECRET", "activity-secret-xyz"),
    ]);
    let authorized_guild = NonZeroU64::new(987_654_321_098_765_432).unwrap();
    record_guild(&state.db, authorized_guild).expect("record guild");

    let app = build_router(state.clone());

    // Public config exposes only enabled + clientId (never clientSecret).
    let cfg_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cfg_res.status(), StatusCode::OK);
    let cfg_bytes = cfg_res.into_body().collect().await.unwrap().to_bytes();
    let cfg_text = String::from_utf8(cfg_bytes.to_vec()).unwrap();
    assert!(!cfg_text.contains("activity-secret-xyz"));
    let cfg_val: serde_json::Value = serde_json::from_str(&cfg_text).unwrap();
    assert_eq!(cfg_val["enabled"], true);
    assert_eq!(cfg_val["clientId"], "111222333444555666");

    // Unauthenticated session request is rejected with 401.
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Sign a viewer token using the same server secret derivation for an unauthorized guild -> 403.
    let secret = b"pentelho-discord-activity-v1:activity-secret-xyz:test-jwt-secret";
    let wrong_guild_token = sign_viewer_token(
        &ActivityViewerClaims {
            user_id: "123456789012345678".to_owned(),
            username: "viewer".to_owned(),
            guild_id: "999999999999999999".to_owned(),
            channel_id: "555555555555555555".to_owned(),
            instance_id: "inst-1".to_owned(),
            exp: unix_now_secs() + 600,
        },
        secret,
    )
    .unwrap();
    let forbidden = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {wrong_guild_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // Valid token for authorized guild -> 200 OK on /api/activity/session, 401 on admin routes!
    let valid_token = sign_viewer_token(
        &ActivityViewerClaims {
            user_id: "123456789012345678".to_owned(),
            username: "viewer".to_owned(),
            guild_id: authorized_guild.to_string(),
            channel_id: "555555555555555555".to_owned(),
            instance_id: "inst-1".to_owned(),
            exp: unix_now_secs() + 600,
        },
        secret,
    )
    .unwrap();

    // Admin routes must NEVER accept an Activity viewer token.
    for admin_uri in ["/api/settings", "/api/host-admin/overview"] {
        let admin_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(admin_uri)
                    .header(header::AUTHORIZATION, format!("Bearer {valid_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            admin_res.status(),
            StatusCode::UNAUTHORIZED,
            "Activity token must not access {admin_uri}"
        );
    }

    // Publish a Discord video session through the unified VideoDistributor factory.
    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let media_stream = Arc::new(LiveWebmStream::new(1280, 720));
    // Push a synthetic VP8 keyframe RTP packet so late joiners receive init + cluster immediately.
    let mut vp8_pkt = vec![0u8; 16];
    vp8_pkt[0] = 0x80;
    vp8_pkt[1] = 0x80 | 0x60; // Marker=1
    vp8_pkt[4..8].copy_from_slice(&90_000u32.to_be_bytes());
    vp8_pkt[12] = 0x10; // S=1
    vp8_pkt[13] = 0x10; // keyframe (bit 0 = 0)
    media_stream.push_video_rtp(&vp8_pkt);

    state.media_video.notify_session_started(VideoSessionInfo {
        session_id: "discord-sess-1".to_owned(),
        title: "Demo Discord Video".to_owned(),
        target: MediaTarget::Discord,
        publisher,
        media_stream: Arc::clone(&media_stream),
    });

    // Request live WebM stream and verify EBML header + keyframe cluster arrive cleanly.
    let stream_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/activity/stream?token={valid_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream_res.status(), StatusCode::OK);
    assert_eq!(
        stream_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "video/webm; codecs=\"vp8, opus\""
    );

    // End session so the HTTP stream finishes cleanly and we can collect the bytes.
    state
        .media_video
        .notify_session_ended("discord-sess-1")
        .await;
    let stream_bytes = stream_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&stream_bytes[0..4], &[0x1A, 0x45, 0xDF, 0xA3]); // EBML magic
    assert!(
        stream_bytes
            .windows(4)
            .any(|w| w == [0x1F, 0x43, 0xB6, 0x75])
    ); // WebM Cluster
}
