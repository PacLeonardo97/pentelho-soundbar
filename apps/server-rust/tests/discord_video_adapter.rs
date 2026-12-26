use std::collections::HashMap;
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
    ActivityViewerClaims, unix_now_secs,
};
use soundbot_server::infrastructure::media::webm_stream::LiveWebmStream;
use soundbot_server::infrastructure::media::webrtc_publisher::{IceConfig, WebRtcPublisher};
use soundbot_server::infrastructure::repositories::queue::{
    MediaQueueRecord, MediaQueueRequestContext,
};
use tower::ServiceExt;

const TEST_SECRET: &[u8] = b"pentelho-discord-activity-v2:activity-secret-xyz:test-jwt-secret";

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

fn issue_test_token(
    state: &AppState,
    user_id: u64,
    guild_id: u64,
    channel_id: u64,
    instance_id: &str,
) -> String {
    let (_, token) = state
        .discord_video
        .sessions()
        .issue_session(
            ActivityViewerClaims {
                jti: String::new(),
                user_id: user_id.to_string(),
                username: format!("viewer-{user_id}"),
                guild_id: guild_id.to_string(),
                channel_id: channel_id.to_string(),
                instance_id: instance_id.to_owned(),
                exp: unix_now_secs() + 600,
            },
            TEST_SECRET,
        )
        .expect("issue session");
    token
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
async fn activity_routes_fail_closed_when_disabled_or_gateway_disconnected() {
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

    // Enabled, but Gateway disconnected -> fail-closed 503 even with a signed token.
    let (_dir_disc, state_disc) = build_test_state(&[
        ("DISCORD_ACTIVITY_ENABLED", "true"),
        ("DISCORD_ACTIVITY_CLIENT_ID", "111222333444555666"),
        ("DISCORD_ACTIVITY_CLIENT_SECRET", "activity-secret-xyz"),
    ]);
    let token = issue_test_token(&state_disc, 1001, 9001, 5001, "inst-1");
    let app_disc = build_router(state_disc);
    let res = app_disc
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn activity_enforces_voice_presence_scope_binding_refresh_revoke_and_admin_isolation() {
    let (_dir, state) = build_test_state(&[
        ("DISCORD_ACTIVITY_ENABLED", "true"),
        ("DISCORD_ACTIVITY_CLIENT_ID", "111222333444555666"),
        ("DISCORD_ACTIVITY_CLIENT_SECRET", "activity-secret-xyz"),
    ]);
    let guild_a = 987_654_321_098_765_432_u64;
    let chan_a = 555_555_555_555_555_555_u64;
    let chan_other = 666_666_666_666_666_666_u64;
    let user_1 = 123_456_789_012_345_678_u64;
    let user_2 = 223_456_789_012_345_678_u64;
    let user_outside = 323_456_789_012_345_678_u64;

    state
        .discord
        .seed_gateway_voice_presence(guild_a, chan_a, Some(user_1), true);
    state
        .discord
        .seed_gateway_voice_presence(guild_a, chan_a, Some(user_2), false);
    state
        .discord
        .seed_gateway_voice_presence(guild_a, chan_other, Some(user_outside), false);

    let app = build_router(state.clone());

    // Public config never exposes clientSecret.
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
    let cfg_text = String::from_utf8(
        cfg_res
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(!cfg_text.contains("activity-secret-xyz"));

    // Tokens for: (a) authorized user_1 in (guild_a, chan_a, inst-1),
    //             (b) user_2 in same channel but DIFFERENT instance (inst-2),
    //             (c) user_outside in DIFFERENT channel (chan_other).
    let token_u1 = issue_test_token(&state, user_1, guild_a, chan_a, "inst-1");
    let token_u2_other_inst = issue_test_token(&state, user_2, guild_a, chan_a, "inst-2");
    let token_outside = issue_test_token(&state, user_outside, guild_a, chan_other, "inst-1");

    // Admin routes reject Activity Bearer token with 401.
    for admin_uri in ["/api/settings", "/api/host-admin/overview"] {
        let admin_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(admin_uri)
                    .header(header::AUTHORIZATION, format!("Bearer {token_u1}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_res.status(), StatusCode::UNAUTHORIZED);
    }

    // Start active Discord video session via unified VideoDistributor.
    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let media_stream = Arc::new(LiveWebmStream::new(1280, 720));
    let mut vp8_pkt = vec![0u8; 16];
    vp8_pkt[0] = 0x80;
    vp8_pkt[1] = 0x80 | 0x60;
    vp8_pkt[4..8].copy_from_slice(&90_000u32.to_be_bytes());
    vp8_pkt[12] = 0x10;
    vp8_pkt[13] = 0x10;
    media_stream.push_video_rtp(&vp8_pkt);

    state.media_video.notify_session_started(VideoSessionInfo {
        session_id: "discord-sess-1".to_owned(),
        title: "Demo Discord Video".to_owned(),
        target: MediaTarget::Discord,
        publisher,
        media_stream: Arc::clone(&media_stream),
    });

    // Query-string token is NEVER accepted on /api/activity/stream (must use Bearer header).
    let query_token_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/activity/stream?token={token_u1}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(query_token_res.status(), StatusCode::UNAUTHORIZED);

    // Authorized user_1 binds (guild_a, chan_a, inst-1) and streams valid WebM via Bearer header.
    let stream_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/stream")
                .header(header::AUTHORIZATION, format!("Bearer {token_u1}"))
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
    assert_eq!(stream_res.headers().get("x-accel-buffering").unwrap(), "no");

    // Cross-channel user is rejected with 403.
    let cross_chan = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {token_outside}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_chan.status(), StatusCode::FORBIDDEN);

    // Cross-instance user in same channel is rejected with 403 once broadcast is bound to inst-1.
    let cross_inst = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {token_u2_other_inst}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_inst.status(), StatusCode::FORBIDDEN);

    // Token refresh rotates jti and invalidates old token.
    let refresh_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/activity/refresh")
                .header(header::AUTHORIZATION, format!("Bearer {token_u1}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(refresh_res.status(), StatusCode::OK);
    let refresh_body: serde_json::Value =
        serde_json::from_slice(&refresh_res.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    let refreshed_token = refresh_body["viewerToken"].as_str().unwrap().to_owned();
    assert_ne!(refreshed_token, token_u1);

    // Old token is now revoked (401), refreshed token succeeds (200).
    let old_rejected = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {token_u1}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(old_rejected.status(), StatusCode::UNAUTHORIZED);

    let refreshed_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {refreshed_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(refreshed_ok.status(), StatusCode::OK);

    // Leaving voice channel immediately blocks revalidation (403).
    state.discord.remove_gateway_voice_presence(guild_a, user_1);
    let after_leave = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {refreshed_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_leave.status(), StatusCode::FORBIDDEN);

    // Explicit revoke invalidates the token even if user rejoins.
    state
        .discord
        .seed_gateway_voice_presence(guild_a, chan_a, Some(user_1), true);
    let revoke_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/activity/revoke")
                .header(header::AUTHORIZATION, format!("Bearer {refreshed_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoke_res.status(), StatusCode::OK);
    let after_revoke = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/activity/session")
                .header(header::AUTHORIZATION, format!("Bearer {refreshed_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);

    // End session and verify streamed bytes start with EBML header + WebM Cluster.
    state
        .media_video
        .notify_session_ended("discord-sess-1")
        .await;
    let stream_bytes = stream_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&stream_bytes[0..4], &[0x1A, 0x45, 0xDF, 0xA3]);
    assert!(
        stream_bytes
            .windows(4)
            .any(|w| w == [0x1F, 0x43, 0xB6, 0x75])
    );
}

async fn login_admin(app: &axum::Router) -> String {
    let login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "secret123" }).to_string(),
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

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn video_endpoints_reject_missing_or_invalid_target_and_isolate_all_three_queues() {
    let (_dir, state) = build_test_state(&[]);
    let app = build_router(state.clone());
    let cookie = login_admin(&app).await;

    // 1. Missing or invalid target must return 400 (no silent fallback to TeamSpeak).
    for (uri, payload) in [
        (
            "/api/videos/queue",
            json!({ "provider": "torrent", "title": "Sem destino" }),
        ),
        (
            "/api/videos/queue",
            json!({ "provider": "torrent", "title": "Destino invalido", "target": "twitch" }),
        ),
        ("/api/videos/player/play", json!({ "provider": "local" })),
        (
            "/api/videos/player/play",
            json!({ "provider": "local", "target": "invalid_platform" }),
        ),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {uri}"
        );
    }

    let bad_query = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/videos/queue?target=invalid_platform")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_query.status(), StatusCode::BAD_REQUEST);

    // 2. Keep player active so POST /api/videos/queue persists items into each platform's queue.
    let active_video: soundbot_server::infrastructure::repositories::video::VideoItem =
        serde_json::from_value(json!({
            "id": "00000000-0000-7000-8000-000000000099",
            "title": "Active Video",
            "description": "",
            "provider": "local",
            "mimeType": "video/mp4",
            "duration": 60.0,
            "sizeBytes": 0,
            "width": 1280,
            "height": 720,
            "fps": 24.0,
            "thumbnailUrl": "",
            "createdAt": "",
            "sourceUrl": null
        }))
        .unwrap();
    state.video_player.start(active_video);

    for (target, title) in [
        ("web", "Video Web"),
        ("teamspeak", "Video TeamSpeak"),
        ("discord", "Video Discord"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/videos/queue")
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "provider": "torrent",
                            "title": title,
                            "sourceUrl": "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
                            "target": target
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "enqueue for {target}");
    }

    // 3. Each platform's queue returns exclusively its own video and targetAdapter.
    for (target, expected_title) in [
        ("web", "Video Web"),
        ("teamspeak", "Video TeamSpeak"),
        ("discord", "Video Discord"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/videos/queue?page=1&limit=20&target={target}"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let parsed: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(parsed["meta"]["total"], 1);
        assert_eq!(parsed["data"][0]["targetAdapter"], target);
        assert_eq!(parsed["data"][0]["title"], expected_title);
    }

    // 4. Prefetch peek_for strictly respects the active platform's queue.
    let discord_head = state
        .queue
        .repo()
        .peek_for(Some(MediaTarget::Discord))
        .unwrap()
        .expect("discord head");
    assert_eq!(discord_head.target_adapter, MediaTarget::Discord);
    assert_eq!(discord_head.payload["title"], "Video Discord");
}
