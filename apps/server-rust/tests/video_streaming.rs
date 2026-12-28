use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::media::webrtc_publisher::{IceConfig, WebRtcPublisher};
use soundbot_server::infrastructure::repositories::video::{NewVideo, VideoRepository};
use soundbot_server::infrastructure::teamspeak::stream_signaling::{
    ParsedSignal, StreamNotification, build_respond_join_stream_cmd, build_setup_stream_cmd,
    build_stop_stream_cmd, build_stream_signaling_cmd, encode_ice_candidate_signal,
    parse_signaling_json, parse_stream_notification,
};
use tokio::net::UdpSocket;
use tokio::process::Command;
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

#[test]
fn ts6_screen_share_wire_protocol_matches_honeybbq_spec() {
    let setup = build_setup_stream_cmd("Video Stream", 1_500_000, true).expect("setupstream");
    assert_eq!(
        setup,
        "setupstream name=Video\\sStream type=2 bitrate=1500000 accessibility=1 mode=1 viewer_limit=0 audio=1"
    );

    let respond = build_respond_join_stream_cmd("stream-1", 42, "v=0", true).expect("respond");
    assert_eq!(
        respond,
        "respondjoinstreamrequest id=stream-1 clid=42 msg= offer=v=0 decision=1"
    );

    let ice_json = encode_ice_candidate_signal(
        "candidate:1 1 UDP 2122252543 192.168.1.2 50000 typ host",
        Some("0"),
        Some(0),
    );
    let sig_cmd = build_stream_signaling_cmd("stream-1", 42, &ice_json).expect("streamsignaling");
    assert!(sig_cmd.starts_with("streamsignaling id=stream-1 clid=42 json="));

    let stop = build_stop_stream_cmd("stream-1").expect("stopstream");
    assert_eq!(stop, "stopstream id=stream-1 reason=0");

    assert_eq!(
        parse_stream_notification("notifystreamstarted id=stream-1 clid=12 name=Video\\sStream"),
        Some(StreamNotification::StreamStarted {
            stream_id: "stream-1".to_owned(),
            owner_client_id: 12,
            name: "Video Stream".to_owned(),
        })
    );
    assert_eq!(
        parse_stream_notification("notifyjoinstreamrequest id=stream-1 clid=42 msg= is_remove=0"),
        Some(StreamNotification::JoinStreamRequest {
            stream_id: "stream-1".to_owned(),
            viewer_client_id: 42,
            message: String::new(),
            is_remove: false,
        })
    );
    assert_eq!(
        parse_signaling_json(&ice_json),
        ParsedSignal::IceCandidate {
            candidate: "candidate:1 1 UDP 2122252543 192.168.1.2 50000 typ host".to_owned(),
            sdp_mid: Some("0".to_owned()),
            sdp_mline_index: Some(0),
        }
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn ffmpeg_produces_vp8_and_opus_rtp_packets_for_webrtc_publisher() {
    let video_sock = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind video udp");
    let video_port = video_sock.local_addr().expect("video addr").port();
    let audio_sock = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind audio udp");
    let audio_port = audio_sock.local_addr().expect("audio addr").port();

    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let offer = publisher
        .create_offer_for_viewer(1)
        .await
        .expect("create WebRTC offer");
    assert!(offer.contains("VP8/90000"));
    assert!(offer.contains("opus/48000"));
    assert!(offer.contains("a=sendonly"));
    assert!(
        offer.find("m=audio").expect("m=audio") < offer.find("m=video").expect("m=video"),
        "TS6 expects m=audio before m=video"
    );
    assert!(
        offer.len() < 4096,
        "SDP offer must stay compact for TS6 9150-byte line limit, got {} bytes",
        offer.len()
    );

    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24:duration=0.4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.4",
            "-map",
            "0:v:0",
            "-an",
            "-c:v",
            "libvpx",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-payload_type",
            "96",
            "-f",
            "rtp",
            &format!("rtp://127.0.0.1:{video_port}?pkt_size=1200"),
            "-map",
            "1:a:0",
            "-vn",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-c:a",
            "libopus",
            "-b:a",
            "96k",
            "-frame_duration",
            "20",
            "-payload_type",
            "111",
            "-f",
            "rtp",
            &format!("rtp://127.0.0.1:{audio_port}?pkt_size=1200"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn ffmpeg rtp");

    let mut video_packets = 0usize;
    let mut audio_packets = 0usize;
    let mut vbuf = vec![0u8; 2048];
    let mut abuf = vec![0u8; 2048];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);

    while tokio::time::Instant::now() < deadline && (video_packets < 5 || audio_packets < 5) {
        tokio::select! {
            Ok(n) = video_sock.recv(&mut vbuf) => {
                if n >= 12 {
                    let _ = publisher.write_video_rtp(&vbuf[..n]).await;
                    video_packets += 1;
                }
            }
            Ok(n) = audio_sock.recv(&mut abuf) => {
                if n >= 12 {
                    let _ = publisher.write_audio_rtp(&abuf[..n]).await;
                    audio_packets += 1;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }

    let _ = child.kill().await;
    publisher.close_all().await;

    assert!(
        video_packets >= 5,
        "expected >= 5 VP8 RTP packets, got {video_packets}"
    );
    assert!(
        audio_packets >= 5,
        "expected >= 5 Opus RTP packets, got {audio_packets}"
    );
}

#[tokio::test]
async fn video_play_and_stop_endpoints_update_state_and_record_history() {
    let (state, _dir) = test_state();
    let video_id = Uuid::new_v4().to_string();
    let video_file = state.env.storage.videos_dir.join("sample.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=5:size=160x90:rate=24",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "5",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-y",
        ])
        .arg(&video_file)
        .status()
        .await
        .expect("generate real test mp4");
    assert!(status.success(), "ffmpeg test fixture failed");

    VideoRepository::new(state.db.clone())
        .insert(&NewVideo {
            id: video_id.clone(),
            title: "Sample Broadcast".to_owned(),
            description: "24fps".to_owned(),
            stored_filename: "sample.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            duration: 60.0,
            width: 1280,
            height: 720,
            fps: 24.0,
            size_bytes: 9,
        })
        .expect("insert video");

    let app = build_router(state);
    let cookie = login(&app).await;

    let (s, _, playing) = send(
        &app,
        Method::POST,
        "/api/videos/player/play",
        Some(&cookie),
        Some(json!({ "provider": "local", "videoId": video_id, "target": "teamspeak" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(playing["state"], "PLAYING");
    assert_eq!(playing["fps"], 24);

    let (s, _, hist) = send(
        &app,
        Method::GET,
        "/api/videos/history?page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(hist["meta"]["total"], 1);
    assert_eq!(hist["data"][0]["video"]["title"], "Sample Broadcast");

    let (s, _, stopped) = send(
        &app,
        Method::POST,
        "/api/videos/player/stop",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(stopped["state"], "IDLE");
}

#[tokio::test]
#[ignore = "requires internet access for live YouTube yt-dlp -> ffmpeg RTP pipe test"]
#[allow(clippy::too_many_lines)]
async fn live_youtube_video_ytdlp_pipe_produces_vp8_and_opus_rtp() {
    let video_sock = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind video udp");
    let video_port = video_sock.local_addr().expect("video addr").port();
    let audio_sock = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind audio udp");
    let audio_port = audio_sock.local_addr().expect("audio addr").port();

    let mut yt = Command::new("yt-dlp")
        .args([
            "--no-playlist",
            "--no-warnings",
            "--quiet",
            "-f",
            "best[height<=720]/best",
            "-o",
            "-",
            "https://www.youtube.com/watch?v=BZmHecQXjcY",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn yt-dlp");

    let mut ff = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-re",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            "scale=1280:720:force_original_aspect_ratio=decrease:force_divisible_by=2,fps=24",
            "-c:v",
            "libvpx",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-payload_type",
            "96",
            "-f",
            "rtp",
            &format!("rtp://127.0.0.1:{video_port}?pkt_size=1200"),
            "-map",
            "0:a:0?",
            "-vn",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-c:a",
            "libopus",
            "-b:a",
            "96k",
            "-frame_duration",
            "20",
            "-payload_type",
            "111",
            "-f",
            "rtp",
            &format!("rtp://127.0.0.1:{audio_port}?pkt_size=1200"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn ffmpeg");

    if let (Some(mut yt_out), Some(mut ff_in)) = (yt.stdout.take(), ff.stdin.take()) {
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut yt_out, &mut ff_in).await;
        });
    }

    let mut video_packets = 0usize;
    let mut audio_packets = 0usize;
    let mut vbuf = vec![0u8; 2048];
    let mut abuf = vec![0u8; 2048];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);

    while tokio::time::Instant::now() < deadline && (video_packets < 10 || audio_packets < 10) {
        tokio::select! {
            Ok(n) = video_sock.recv(&mut vbuf) => {
                if n >= 12 {
                    video_packets += 1;
                }
            }
            Ok(n) = audio_sock.recv(&mut abuf) => {
                if n >= 12 {
                    audio_packets += 1;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }

    let _ = ff.kill().await;
    let _ = yt.kill().await;

    assert!(
        video_packets >= 10,
        "expected >= 10 live YouTube VP8 RTP packets, got {video_packets}"
    );
    assert!(
        audio_packets >= 10,
        "expected >= 10 live YouTube Opus RTP packets, got {audio_packets}"
    );
}
