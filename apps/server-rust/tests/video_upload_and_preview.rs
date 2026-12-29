use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::history::MediaTarget;
use soundbot_server::domain::media::VideoSessionInfo;
use soundbot_server::domain::now_playing::{
    NowPlayingState, NowPlayingTransport, VideoSessionMeta,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::discord::activity_auth::{
    ActivityViewerClaims, unix_now_secs,
};
use soundbot_server::infrastructure::media::webm_stream::LiveWebmStream;
use soundbot_server::infrastructure::media::webrtc_publisher::{IceConfig, WebRtcPublisher};
use streamforge_rs::ffmpeg::mixed_av::{MixedAvConfig, MixedAvInput, MixedAvPacket};
use streamforge_rs::ffmpeg::{Config as FfmpegConfig, Ffmpeg};
use tower::ServiceExt;

fn build_test_state() -> (tempfile::TempDir, AppState, Router) {
    let dir = tempfile::tempdir().expect("tempdir");
    let vars = HashMap::from([
        ("NODE_ENV".to_owned(), "test".to_owned()),
        ("ADMIN_USERNAME".to_owned(), "admin".to_owned()),
        ("ADMIN_PASSWORD".to_owned(), "secret123".to_owned()),
        ("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned()),
        ("DISCORD_ACTIVITY_ENABLED".to_owned(), "true".to_owned()),
        (
            "DISCORD_ACTIVITY_CLIENT_ID".to_owned(),
            "111222333444555666".to_owned(),
        ),
        (
            "DISCORD_ACTIVITY_CLIENT_SECRET".to_owned(),
            "activity-secret-xyz".to_owned(),
        ),
    ]);
    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let state = AppState::new(env, db).expect("state");
    let app = build_router(state.clone());
    (dir, state, app)
}

async fn login_cookie(app: &Router) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "secret123" }).to_string(),
                ))
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(res.status(), StatusCode::OK);
    res.headers()
        .get(header::SET_COOKIE)
        .expect("set-cookie")
        .to_str()
        .expect("str")
        .split(';')
        .next()
        .expect("cookie pair")
        .to_owned()
}

fn generate_sample_mp4(path: &std::path::Path) -> bool {
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=320x240:r=15:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(path)
        .status();
    matches!(status, Ok(s) if s.success())
}

fn build_multipart_body(
    boundary: &str,
    filename: &str,
    content_type: &str,
    file_bytes: &[u8],
    title: &str,
    description: &str,
) -> Vec<u8> {
    let mut body = Vec::new();
    let _ = write!(
        body,
        "--{boundary}\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\n{title}\r\n"
    );
    let _ = write!(
        body,
        "--{boundary}\r\nContent-Disposition: form-data; name=\"description\"\r\n\r\n{description}\r\n"
    );
    let _ = write!(
        body,
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
    );
    body.extend_from_slice(file_bytes);
    let _ = write!(body, "\r\n--{boundary}--\r\n");
    body
}

fn read_ebml_vint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let first = *bytes.get(*pos)?;
    let leading_zeros = first.leading_zeros() as usize;
    if leading_zeros >= 8 {
        return None;
    }
    let width = leading_zeros + 1;
    if *pos + width > bytes.len() {
        return None;
    }
    let mask = if width >= 8 { 0 } else { 0xFF >> width };
    let mut value = u64::from(first & mask);
    for i in 1..width {
        value = (value << 8) | u64::from(bytes[*pos + i]);
    }
    *pos += width;
    Some(value)
}

/// Validates the exact Chromium MSE `WebMClusterParser::OnBlock` invariant:
/// every `SimpleBlock` across BOTH tracks in a Cluster has non-decreasing absolute timecode,
/// and every track's own timestamps are strictly increasing.
fn assert_chromium_mse_cluster_order(label: &str, bytes: &[u8]) {
    let cluster_magic = [0x1F_u8, 0x43, 0xB6, 0x75];
    let first_cluster = bytes
        .windows(4)
        .position(|w| w == cluster_magic)
        .expect("WebM stream must contain at least one Cluster");
    let mut pos = first_cluster;
    let mut cluster_ts: u64 = 0;
    let mut prev_global_block_ts: Option<u64> = None;
    let mut prev_track_ts: HashMap<u64, u64> = HashMap::new();
    let mut total_blocks = 0usize;

    while pos < bytes.len() {
        if bytes[pos..].starts_with(&cluster_magic) {
            pos += 4;
            // Unknown-size Cluster header (8 bytes: 0x01 FF FF FF FF FF FF FF)
            let _ = read_ebml_vint(bytes, &mut pos).expect("cluster size");
            assert_eq!(
                bytes[pos], 0xE7,
                "{label}: Cluster must start with Timecode (0xE7)"
            );
            pos += 1;
            let tc_len = usize::try_from(read_ebml_vint(bytes, &mut pos).expect("tc len")).unwrap();
            let mut tc = 0u64;
            for b in &bytes[pos..pos + tc_len] {
                tc = (tc << 8) | u64::from(*b);
            }
            pos += tc_len;
            if let Some(prev) = prev_global_block_ts {
                assert!(
                    tc >= prev,
                    "{label}: Cluster timecode {tc} < previous block timecode {prev}"
                );
            }
            cluster_ts = tc;
        } else if bytes[pos] == 0xA3 {
            pos += 1;
            let block_len =
                usize::try_from(read_ebml_vint(bytes, &mut pos).expect("block len")).unwrap();
            let block_end = pos + block_len;
            let track = read_ebml_vint(bytes, &mut pos).expect("track vint");
            let rel_ms = i16::from_be_bytes([bytes[pos], bytes[pos + 1]]);
            assert!(
                rel_ms >= 0,
                "{label}: SimpleBlock has negative relative timecode {rel_ms}"
            );
            let abs_ms = cluster_ts + u64::try_from(rel_ms).unwrap();
            if let Some(prev) = prev_global_block_ts {
                assert!(
                    abs_ms >= prev,
                    "{label}: Got a block with a timecode ({abs_ms}) before the previous block ({prev})"
                );
            }
            if let Some(&prev_t) = prev_track_ts.get(&track) {
                assert!(
                    abs_ms > prev_t,
                    "{label}: track {track} DTS not strictly monotonic ({abs_ms} <= {prev_t})"
                );
            }
            prev_global_block_ts = Some(abs_ms);
            prev_track_ts.insert(track, abs_ms);
            total_blocks += 1;
            pos = block_end;
        } else {
            panic!(
                "{label}: unexpected EBML element 0x{:02X} at offset {pos}",
                bytes[pos]
            );
        }
    }

    assert!(
        total_blocks >= 30,
        "{label}: expected >= 30 blocks, got {total_blocks}"
    );
}

fn assert_ffmpeg_decodes_webm(label: &str, bytes: &[u8]) {
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-v",
            "error",
            "-i",
            "pipe:0",
            "-f",
            "null",
            "-",
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ffmpeg verifier");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(bytes)
        .expect("write webm bytes");
    let out = child.wait_with_output().expect("ffmpeg wait");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "{label} WebM failed ffmpeg continuous decode (len={}): {stderr}",
        bytes.len()
    );
    assert!(
        stderr.trim().is_empty(),
        "{label} WebM produced ffmpeg decode warnings/errors: {stderr}"
    );
}

fn drain_webm_rx(rx: &mut tokio::sync::broadcast::Receiver<Arc<[u8]>>, out: &mut Vec<u8>) {
    while let Ok(chunk) = rx.try_recv() {
        if !chunk.is_empty() {
            out.extend_from_slice(&chunk);
        }
    }
}

#[tokio::test]
async fn live_webm_stream_from_real_mixed_av_rtp_decodes_cleanly_for_initial_and_late_viewers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mp4_path = dir.path().join("sample.mp4");
    if !generate_sample_mp4(&mp4_path) {
        return;
    }

    let ffmpeg = Ffmpeg::new(FfmpegConfig::default()).expect("ffmpeg");
    let config = MixedAvConfig {
        width: 320,
        height: 240,
        fps: 15,
        video_bitrate_kbps: 300,
        audio_bitrate_kbps: 64,
        threads: 2,
        seek_secs: 0.0,
        hardware_encoder: None,
        hardware_decoder: None,
    };

    let mut session = ffmpeg
        .spawn_mixed_av_rtp(MixedAvInput::LocalFile(mp4_path), config, Arc::new(|| 1.0))
        .await
        .expect("spawn mixed av rtp");

    let webm = Arc::new(LiveWebmStream::new(320, 240));
    let mut viewer1 = webm.subscribe().expect("viewer1 subscribe");
    let mut viewer1_bytes = viewer1.init_segment.to_vec();
    for chunk in &viewer1.gop_chunks {
        viewer1_bytes.extend_from_slice(chunk);
    }

    let mut viewer2_bytes: Option<Vec<u8>> = None;
    let mut viewer2_rx: Option<tokio::sync::broadcast::Receiver<Arc<[u8]>>> = None;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), session.recv_packet()).await {
            Ok(Some(MixedAvPacket::Video { bytes: pkt, .. })) => webm.push_video_rtp(&pkt),
            Ok(Some(MixedAvPacket::Audio { bytes: pkt })) => webm.push_audio_rtp(&pkt),
            Ok(None) | Err(_) => break,
        }

        drain_webm_rx(&mut viewer1.receiver, &mut viewer1_bytes);
        if let (Some(rx2), Some(buf2)) = (viewer2_rx.as_mut(), viewer2_bytes.as_mut()) {
            drain_webm_rx(rx2, buf2);
        }

        if viewer2_bytes.is_none() && webm.metrics().video_frames >= 10 {
            let sub2 = webm.subscribe().expect("viewer2 subscribe");
            let mut buf2 = sub2.init_segment.to_vec();
            for gop in &sub2.gop_chunks {
                buf2.extend_from_slice(gop);
            }
            viewer2_bytes = Some(buf2);
            viewer2_rx = Some(sub2.receiver);
        }
    }

    drain_webm_rx(&mut viewer1.receiver, &mut viewer1_bytes);
    if let (Some(rx2), Some(buf2)) = (viewer2_rx.as_mut(), viewer2_bytes.as_mut()) {
        drain_webm_rx(rx2, buf2);
    }

    webm.close();
    session.shutdown().await;

    let metrics = webm.metrics();
    assert!(metrics.video_frames >= 15);
    assert!(metrics.video_keyframes >= 1);
    assert!(metrics.audio_frames >= 20);

    assert_chromium_mse_cluster_order("initial_viewer", &viewer1_bytes);
    assert_ffmpeg_decodes_webm("initial_viewer", &viewer1_bytes);
    let viewer2_stream = viewer2_bytes.expect("late joiner subscribed");
    assert_chromium_mse_cluster_order("late_joiner", &viewer2_stream);
    assert_ffmpeg_decodes_webm("late_joiner", &viewer2_stream);
}

async fn post_multipart_upload(
    app: &Router,
    cookie: &str,
    boundary: &str,
    body: Vec<u8>,
) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/videos/upload")
                .header(header::COOKIE, cookie)
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .expect("req"),
        )
        .await
        .expect("res")
}

#[tokio::test]
async fn video_upload_streams_valid_mp4_rejects_invalid_and_cleans_temp_files() {
    let (_dir, state, app) = build_test_state();
    let cookie = login_cookie(&app).await;

    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/videos/upload")
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let boundary = "----PentelhoUploadBoundary";
    let bad_ext = post_multipart_upload(
        &app,
        &cookie,
        boundary,
        build_multipart_body(boundary, "notes.txt", "text/plain", b"hello", "Notes", ""),
    )
    .await;
    assert_eq!(bad_ext.status(), StatusCode::BAD_REQUEST);

    let corrupt = post_multipart_upload(
        &app,
        &cookie,
        boundary,
        build_multipart_body(
            boundary,
            "corrupt.mp4",
            "video/mp4",
            b"not a real mp4 file payload",
            "Corrupt",
            "",
        ),
    )
    .await;
    assert_eq!(corrupt.status(), StatusCode::BAD_REQUEST);

    let leftover_tmps: Vec<_> = std::fs::read_dir(&state.env.storage.videos_dir)
        .expect("read videos dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftover_tmps.is_empty(), "leftover tmp: {leftover_tmps:?}");

    let tmp = tempfile::tempdir().expect("tmp");
    let mp4_path = tmp.path().join("upload_sample.mp4");
    if !generate_sample_mp4(&mp4_path) {
        return;
    }
    let mp4_bytes = std::fs::read(&mp4_path).expect("read mp4");
    let ok_res = post_multipart_upload(
        &app,
        &cookie,
        boundary,
        build_multipart_body(
            boundary,
            "upload_sample.mp4",
            "video/mp4",
            &mp4_bytes,
            "Uploaded Clip",
            "Test description",
        ),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::CREATED);
    let created: Value =
        serde_json::from_slice(&ok_res.into_body().collect().await.expect("body").to_bytes())
            .expect("json");
    let video_id = created["id"].as_str().expect("video id");
    assert_eq!(created["title"], "Uploaded Clip");
    assert_eq!(created["provider"], "local");
    assert_eq!(created["width"], 320);
    assert_eq!(created["height"], 240);

    for target in ["web", "teamspeak", "discord"] {
        let enq = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/videos/queue")
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "provider": "local", "videoId": video_id, "target": target })
                            .to_string(),
                    ))
                    .expect("req"),
            )
            .await
            .expect("res");
        assert_eq!(enq.status(), StatusCode::OK, "enqueue failed for {target}");
    }
}

async fn assert_private_video_routes_reject_unauth_and_bearer(app: &Router, activity_token: &str) {
    for uri in [
        "/api/now-playing/video/stream",
        "/api/now-playing/video/diagnostics",
    ] {
        let no_auth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(uri)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("res");
        assert_eq!(no_auth.status(), StatusCode::UNAUTHORIZED);

        let bearer_rejected = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(uri)
                    .header(header::AUTHORIZATION, format!("Bearer {activity_token}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("res");
        assert_eq!(bearer_rejected.status(), StatusCode::UNAUTHORIZED);
    }
}

async fn get_with_cookie(app: &Router, uri: &str, cookie: &str) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(uri)
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res")
}

#[tokio::test]
async fn private_webm_preview_and_diagnostics_require_admin_auth_and_match_target_transport() {
    let (_dir, state, app) = build_test_state();
    let cookie = login_cookie(&app).await;

    let secret = b"pentelho-discord-activity-v2:activity-secret-xyz:test-jwt-secret";
    let (_, activity_token) = state
        .discord_video
        .sessions()
        .issue_session(
            ActivityViewerClaims {
                jti: String::new(),
                user_id: "123456".to_owned(),
                username: "viewer".to_owned(),
                guild_id: "999".to_owned(),
                channel_id: "888".to_owned(),
                instance_id: "inst-1".to_owned(),
                exp: unix_now_secs() + 600,
            },
            secret,
        )
        .expect("issue token");

    assert_private_video_routes_reject_unauth_and_bearer(&app, &activity_token).await;

    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let media_stream = Arc::new(LiveWebmStream::new(1280, 720));
    state.media_video.notify_session_started(VideoSessionInfo {
        session_id: "discord-preview-1".to_owned(),
        title: "Discord Stream".to_owned(),
        target: MediaTarget::Discord,
        publisher: Arc::clone(&publisher),
        media_stream: Arc::clone(&media_stream),
    });

    let snap = state.now_playing.start_video_session(VideoSessionMeta {
        title: "Discord Stream".to_owned(),
        source: "local".to_owned(),
        requested_by: Some("admin".to_owned()),
        target: Some(MediaTarget::Discord),
        duration_ms: Some(60_000),
        state: NowPlayingState::Playing,
        transport_ready: true,
    });
    assert_eq!(snap.target, Some(MediaTarget::Discord));
    assert!(matches!(
        snap.transport,
        Some(NowPlayingTransport::HttpWebm { ref stream_url, .. }) if stream_url == "/api/now-playing/video/stream"
    ));

    let stream_res = get_with_cookie(&app, "/api/now-playing/video/stream", &cookie).await;
    assert_eq!(stream_res.status(), StatusCode::OK);
    assert_eq!(
        stream_res.headers().get(header::CONTENT_TYPE).unwrap(),
        "video/webm; codecs=\"vp8, opus\""
    );

    let diag_res = get_with_cookie(&app, "/api/now-playing/video/diagnostics", &cookie).await;
    assert_eq!(diag_res.status(), StatusCode::OK);
    let diag: Value = serde_json::from_slice(
        &diag_res
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes(),
    )
    .expect("json");
    assert_eq!(diag["target"], "discord");
    assert_eq!(diag["transport"], "http_webm");
    assert!(diag["webm"].is_object());

    let ts_snap = state.now_playing.start_video_session(VideoSessionMeta {
        title: "TS Stream".to_owned(),
        source: "youtube".to_owned(),
        requested_by: Some("admin".to_owned()),
        target: Some(MediaTarget::TeamSpeak),
        duration_ms: Some(120_000),
        state: NowPlayingState::Playing,
        transport_ready: true,
    });
    assert_eq!(ts_snap.target, Some(MediaTarget::TeamSpeak));
    assert!(matches!(
        ts_snap.transport,
        Some(NowPlayingTransport::WebRtc { .. })
    ));
}
