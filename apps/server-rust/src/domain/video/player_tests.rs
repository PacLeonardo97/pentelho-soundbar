use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use rtc::{rtp::packet::Packet, rtp_transceiver::rtp_sender::RtpCodecKind};
use serde_json::{Value, json};
use tokio::process::Command;
use tower::ServiceExt;
use webrtc::{
    media_stream::track_remote::{TrackRemote, TrackRemoteEvent},
    peer_connection::{
        MediaEngine, PeerConnection as RTCPeerConnection, PeerConnectionBuilder,
        PeerConnectionEventHandler, RTCIceGatheringState, RTCPeerConnectionState,
        RTCSessionDescription,
    },
};

use super::*;
use crate::{app::build_router, config::env::Environment, infrastructure::db::Database};

#[derive(Default)]
pub(in crate::domain::video) struct Capture {
    pub video_track: Option<Arc<dyn TrackRemote>>,
    connection: Option<RTCPeerConnectionState>,
    audio: Vec<Packet>,
    pub video: Vec<Packet>,
}
pub(in crate::domain::video) type Captured = Arc<StdMutex<Capture>>;

fn test_state(path: &Path) -> AppState {
    let vars = HashMap::from([
        ("NODE_ENV".into(), "test".into()),
        ("ADMIN_USERNAME".into(), "admin".into()),
        ("ADMIN_PASSWORD".into(), "secret123".into()),
        ("JWT_SECRET".into(), "test-secret".into()),
        ("DATA_DIR".into(), path.to_string_lossy().into_owned()),
    ]);
    AppState::new(
        Environment::from_map(&vars, path).expect("env"),
        Database::open_in_memory().expect("db"),
    )
    .expect("state")
}
async fn fixture(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=red:size=160x120:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-af",
            "volume=0:enable='gte(t,30)'",
            "-t",
            "60",
            "-c:v",
            "mpeg4",
            "-threads",
            "1",
            "-c:a",
            "aac",
        ])
        .arg(path)
        .kill_on_drop(true)
        .status()
        .await
        .expect("fixture ffmpeg");
    assert!(status.success());
}
struct CaptureEvents {
    capture: Captured,
    connected: tokio::sync::mpsc::Sender<()>,
    gathered: tokio::sync::mpsc::Sender<()>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for CaptureEvents {
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        self.capture.lock().expect("capture").connection = Some(state);
        if state == RTCPeerConnectionState::Connected {
            let _ = self.connected.try_send(());
        }
    }
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            let _ = self.gathered.try_send(());
        }
    }
    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        let capture = Arc::clone(&self.capture);
        tokio::spawn(async move {
            let kind = track.kind().await;
            if kind == RtpCodecKind::Video {
                capture.lock().expect("capture").video_track = Some(track.clone());
            }
            while let Some(event) = track.poll().await {
                if let TrackRemoteEvent::OnRtpPacket(packet) = event {
                    let mut captured = capture.lock().expect("capture");
                    match kind {
                        RtpCodecKind::Audio => captured.audio.push(packet),
                        RtpCodecKind::Video => captured.video.push(packet),
                        _ => {}
                    }
                }
            }
        });
    }
}

pub(in crate::domain::video) async fn viewer(
    publisher: &WebRtcPublisher,
    capture: Captured,
) -> Arc<dyn RTCPeerConnection> {
    let mut media = MediaEngine::default();
    media.register_default_codecs().expect("codecs");
    let (gathered, mut gather) = tokio::sync::mpsc::channel(1);
    let (connected, mut connected_rx) = tokio::sync::mpsc::channel(1);
    let peer = Box::pin(
        PeerConnectionBuilder::new()
            .with_media_engine(media)
            .with_handler(Arc::new(CaptureEvents {
                capture,
                connected,
                gathered,
            }))
            .with_udp_addrs(vec!["0.0.0.0:0"])
            .build(),
    )
    .await
    .expect("viewer");
    let offer = publisher.create_offer_for_viewer(1).await.expect("offer");
    peer.set_remote_description(RTCSessionDescription::offer(offer).expect("sdp"))
        .await
        .expect("offer");
    let answer = peer.create_answer(None).await.expect("answer");
    peer.set_local_description(answer)
        .await
        .expect("set answer");
    tokio::time::timeout(Duration::from_secs(5), gather.recv())
        .await
        .expect("gather");
    publisher
        .set_remote_answer(1, peer.local_description().await.expect("local").sdp)
        .await
        .expect("remote");
    tokio::time::timeout(Duration::from_secs(5), connected_rx.recv())
        .await
        .expect("DTLS deadline")
        .expect("DTLS connected");
    Arc::new(peer)
}
async fn http(app: &Router, path: &str, cookie: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(path)
                .header("cookie", cookie)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, serde_json::from_slice(&bytes).expect("JSON"))
}
async fn login(app: &Router) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"username":"admin","password":"secret123"}).to_string(),
                ))
                .expect("request"),
        )
        .await
        .expect("login");
    assert_eq!(response.status(), StatusCode::OK);
    response.headers()["set-cookie"]
        .to_str()
        .expect("cookie")
        .split(';')
        .next()
        .expect("cookie")
        .to_owned()
}
async fn command(app: &Router, cookie: &str, action: &str, body: Value) -> Value {
    let (status, result) = http(app, &format!("/api/videos/player/{action}"), cookie, body).await;
    assert_eq!(status, StatusCode::OK, "{action}: {result}");
    result
}
async fn wait_packets(capture: &Captured, count: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if capture.lock().expect("capture").audio.len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("receive media packets");
}
async fn sample_audio(capture: &Captured) -> Vec<Packet> {
    tokio::time::sleep(Duration::from_millis(250)).await;
    let offset = capture.lock().expect("capture").audio.len();
    wait_packets(capture, offset + 15).await;
    capture.lock().expect("capture").audio[offset..].to_vec()
}
fn ogg_page(packet: &[u8], serial: u32, index: u32, granule: u64, flags: u8) -> Vec<u8> {
    let mut page = b"OggS".to_vec();
    page.extend([0, flags]);
    page.extend(granule.to_le_bytes());
    page.extend(serial.to_le_bytes());
    page.extend(index.to_le_bytes());
    page.extend([0; 4]);
    let count = packet.len() / 255 + 1;
    page.push(u8::try_from(count).expect("segments"));
    page.extend(std::iter::repeat_n(255_u8, count - 1));
    page.push(u8::try_from(packet.len() % 255).expect("lace"));
    page.extend(packet);
    let mut crc = 0_u32;
    for byte in &page {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}
async fn energy(packets: &[Packet], dir: &Path) -> f64 {
    let mut header = b"OpusHead".to_vec();
    header.extend([1, 2]);
    header.extend(0_u16.to_le_bytes());
    header.extend(48_000_u32.to_le_bytes());
    header.extend([0, 0, 0]);
    let mut bytes = ogg_page(&header, 1, 0, 0, 2);
    let mut tags = b"OpusTags".to_vec();
    tags.extend([0; 8]);
    bytes.extend(ogg_page(&tags, 1, 1, 0, 0));
    for (index, packet) in packets.iter().enumerate() {
        bytes.extend(ogg_page(
            &packet.payload,
            1,
            u32::try_from(index + 2).expect("index"),
            u64::try_from(index + 1).expect("granule") * 960,
            if index + 1 == packets.len() { 4 } else { 0 },
        ));
    }
    let path = dir.join("capture.opus");
    std::fs::write(&path, bytes).expect("Ogg capture");
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "s16le", "pipe:1"])
        .kill_on_drop(true)
        .output()
        .await
        .expect("decode Opus");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<_> = output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f64::from(i16::from_le_bytes([b[0], b[1]])))
        .collect();
    // Skip decoder priming before measuring the signal.
    let samples = &samples[3840.min(samples.len())..];
    assert_ne!(samples, &[] as &[f64]);
    samples.iter().map(|v| v * v).sum::<f64>()
        / f64::from(u32::try_from(samples.len()).expect("samples"))
}
fn assert_continuity(packets: &[Packet]) {
    for pair in packets.windows(2) {
        assert_eq!(
            pair[1].header.sequence_number,
            pair[0].header.sequence_number.wrapping_add(1)
        );
        assert!(
            pair[1]
                .header
                .timestamp
                .wrapping_sub(pair[0].header.timestamp)
                < 0x8000_0000
        );
        assert_eq!(pair[0].header.ssrc, pair[1].header.ssrc);
    }
}

#[tokio::test]
async fn http_controls_change_real_media_and_preserve_webrtc() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("clip.mp4");
    fixture(&path).await;
    let state = test_state(dir.path());
    let app = build_router(state.clone());
    let cookie = login(&app).await;
    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let captured = Arc::new(StdMutex::new(Capture::default()));
    let peer = viewer(&publisher, Arc::clone(&captured)).await;
    state
        .video_player
        .set_volume(&state, 100)
        .await
        .expect("volume");
    attach_pipeline(&state, &publisher, &path).await;
    verify_controls(&state, &app, &cookie, &captured, &path, dir.path()).await;
    assert_eq!(
        captured.lock().expect("capture").connection,
        Some(RTCPeerConnectionState::Connected)
    );
    assert_eq!(publisher.viewer_count().await, 1);
    {
        let media = captured.lock().expect("capture");
        assert!(media.audio.len() >= 15);
        assert!(media.video.len() >= 5);
        assert_continuity(&media.audio);
        assert_continuity(&media.video);
    }

    command(&app, &cookie, "stop", json!({})).await;
    assert_eq!(state.video_player.status().state, VideoPlayerState::Idle);
    assert_eq!(publisher.viewer_count().await, 0);
    peer.close().await.expect("close viewer");
}

async fn verify_controls(
    state: &AppState,
    app: &Router,
    cookie: &str,
    capture: &Captured,
    path: &Path,
    dir: &Path,
) {
    let full = energy(&sample_audio(capture).await, dir).await;
    assert!(full > 1000.0, "tone audible: {full}");
    // Volume must work without reopening the input or restarting its video source.
    let renamed = dir.join("open-source.mp4");
    std::fs::rename(path, &renamed).expect("rename open source");
    command(app, cookie, "volume", json!({"volume":25})).await;
    let low = energy(&sample_audio(capture).await, dir).await;
    assert!(
        low / full > 0.02 && low / full < 0.12,
        "quarter gain: {low}/{full}"
    );
    command(app, cookie, "volume", json!({"volume":0})).await;
    let muted = energy(&sample_audio(capture).await, dir).await;
    assert!(muted < 5.0, "muted PCM: {muted}");
    std::fs::rename(renamed, path).expect("restore source");
    let paused = command(app, cookie, "pause", json!({})).await;
    assert_eq!(paused["state"], "PAUSED");
    tokio::time::sleep(Duration::from_millis(150)).await;
    let count = capture.lock().expect("capture").audio.len();
    let video_count = capture.lock().expect("capture").video.len();
    let position = state.video_player.status().position;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(capture.lock().expect("capture").audio.len(), count);
    assert_eq!(state.video_player.status().position, position);
    assert_eq!(capture.lock().expect("capture").video.len(), video_count);
    command(app, cookie, "seek", json!({"position":45.0})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(state.video_player.status().position, 45.0);
    assert_eq!(capture.lock().expect("capture").audio.len(), count);
    command(app, cookie, "volume", json!({"volume":100})).await;
    command(app, cookie, "resume", json!({})).await;
    let silence = energy(&sample_audio(capture).await, dir).await;
    assert!(silence < 5.0, "seek reached silent section: {silence}");
    command(app, cookie, "seek", json!({"position":1.0})).await;
    let tone = energy(&sample_audio(capture).await, dir).await;
    assert!(tone > 1000.0, "backward seek reached tone: {tone}");
    assert!(state.video_player.status().position < 5.0);
    let (status, _) = http(
        app,
        "/api/videos/player/seek",
        cookie,
        json!({"position":61.0}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

async fn attach_pipeline(
    state: &AppState,
    publisher: &Arc<WebRtcPublisher>,
    path: &Path,
) -> String {
    let video:VideoItem=serde_json::from_value(json!({"id":Uuid::new_v4().to_string(),"title":"fixture","description":"","provider":"local","mimeType":"video/mp4","duration":60.0,"sizeBytes":0,"width":160,"height":120,"fps":24.0,"thumbnailUrl":"","createdAt":"","sourceUrl":null})).expect("video");
    state.video_player.start(video.clone());
    let history = record_video_history_start(
        state,
        &video,
        crate::domain::history::MediaTarget::TeamSpeak,
    );
    let stop = Arc::new(AtomicBool::new(false));
    let media_stream = Arc::new(LiveWebmStream::new(
        VIDEO_DEFAULT_WIDTH,
        VIDEO_DEFAULT_HEIGHT,
    ));
    let controls = super::super::pipeline::spawn_pipeline(
        state.clone(),
        Arc::clone(publisher),
        Arc::clone(&media_stream),
        Arc::clone(&stop),
        BroadcastMediaSource::LocalFile {
            path: path.to_string_lossy().into_owned(),
            codec: None,
        },
        history.clone(),
    )
    .await
    .expect("pipeline");
    *state.video_player.session.lock().await = Some(ActiveBroadcast {
        session_id: Uuid::new_v4().to_string(),
        target: crate::domain::history::MediaTarget::TeamSpeak,
        publisher: Arc::clone(publisher),
        media_stream,
        stop_flag: stop,
        history_id: history.clone(),
        controls,
    });
    history
}

#[tokio::test]
async fn seek_end_and_natural_eof_complete_history_and_release_pipeline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("clip.mp4");
    fixture(&path).await;
    let state = test_state(dir.path());
    let app = build_router(state.clone());
    let cookie = login(&app).await;
    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let history = attach_pipeline(&state, &publisher, &path).await;
    command(&app, &cookie, "pause", json!({})).await;
    command(&app, &cookie, "seek", json!({"position":60.0})).await;
    assert_eq!(state.video_player.status().state, VideoPlayerState::Idle);
    assert_history(&state, &history, "completed");
    let history = attach_pipeline(&state, &publisher, &path).await;
    command(&app, &cookie, "seek", json!({"position":59.5})).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while state.video_player.status().state != VideoPlayerState::Idle {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("EOF completes without deadlocking its own stop command");
    assert_history(&state, &history, "completed");
    assert!(state.video_player.session.lock().await.is_none());
    for action in ["pause", "resume"] {
        let (status, _) = http(
            &app,
            &format!("/api/videos/player/{action}"),
            &cookie,
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
}
fn assert_history(state: &AppState, id: &str, status: &str) {
    let actual: String = state
        .db
        .with_conn(|c| c.query_row("SELECT status FROM history WHERE id=?1", [id], |r| r.get(0)))
        .expect("history");
    assert_eq!(actual, status);
}
