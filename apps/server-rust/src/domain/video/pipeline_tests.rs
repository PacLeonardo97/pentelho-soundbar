//! Real `FFmpeg` + authenticated loopback RTCP exercise the production replacement owner.
use super::super::player::playback_control_tests::{Capture, viewer};
use super::*;
use crate::{
    config::env::Environment,
    infrastructure::{db::Database, media::webrtc_publisher::IceConfig},
};
use rtc::rtcp::payload_feedbacks::{
    picture_loss_indication::PictureLossIndication,
    receiver_estimated_maximum_bitrate::ReceiverEstimatedMaximumBitrate,
};
use std::collections::HashMap;

fn state(path: &std::path::Path) -> AppState {
    let vars = HashMap::from([
        ("NODE_ENV".into(), "test".into()),
        ("ADMIN_USERNAME".into(), "admin".into()),
        ("ADMIN_PASSWORD".into(), "fixture-password".into()),
        ("JWT_SECRET".into(), "fixture-secret".into()),
        ("DATA_DIR".into(), path.to_string_lossy().into_owned()),
    ]);
    AppState::new(
        Environment::from_map(&vars, path).unwrap(),
        Database::open_in_memory().unwrap(),
    )
    .unwrap()
}

async fn video(runtime: &mut Runtime) -> Vec<u8> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let packet = runtime
                .segment
                .as_mut()
                .unwrap()
                .session
                .recv_packet()
                .await
                .expect("encoder packet");
            let bytes = match &packet {
                MixedAvPacket::Video { bytes, .. } => Some(bytes.clone()),
                MixedAvPacket::Audio { .. } => None,
            };
            runtime.publish_packet(packet).await;
            if let Some(bytes) = bytes {
                return bytes;
            }
        }
    })
    .await
    .expect("real encoder deadline")
}
async fn sample_encoded_bytes(runtime: &mut Runtime) -> usize {
    let first = video(runtime).await;
    let timestamp = streamforge_rs::rtp::Packet::parse(&first)
        .unwrap()
        .timestamp();
    let mut bytes = first.len();
    loop {
        let packet = video(runtime).await;
        bytes += packet.len();
        if streamforge_rs::rtp::Packet::parse(&packet)
            .unwrap()
            .timestamp()
            .wrapping_sub(timestamp)
            >= 90_000
        {
            return bytes;
        }
    }
}
fn keyframe(bytes: &[u8]) -> bool {
    let packet = streamforge_rs::rtp::Packet::parse(bytes).unwrap();
    let payload = packet.payload();
    if payload[0] & 0x10 == 0 || payload[0] & 0x0f != 0 {
        return false;
    }
    let mut i = 1;
    if payload[0] & 0x80 != 0 {
        let extension = payload[i];
        i += 1;
        if extension & 0x80 != 0 {
            let long = payload[i] & 0x80 != 0;
            i += if long { 2 } else { 1 };
        }
        if extension & 0x40 != 0 {
            i += 1;
        }
        if extension & 0x30 != 0 {
            i += 1;
        }
    }
    payload[i] & 1 == 0
}

type MediaCapture = Arc<Mutex<Capture>>;
type Peer = Arc<dyn webrtc::peer_connection::PeerConnection>;
async fn setup() -> (tempfile::TempDir, Runtime, MediaCapture, Peer) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("generated.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "20",
            "-threads",
            "1",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ])
        .arg(&path)
        .kill_on_drop(true)
        .status()
        .await
        .unwrap();
    assert!(status.success());
    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let capture = Arc::new(Mutex::new(Capture::default()));
    let peer = viewer(&publisher, capture.clone()).await;
    let feedback = publisher.subscribe_feedback().unwrap();
    let epoch = publisher.feedback_membership().0;
    let mut runtime = Runtime {
        state: state(directory.path()),
        ffmpeg: streamforge_rs::ffmpeg::Ffmpeg::new(streamforge_rs::ffmpeg::Config {
            processes: 2,
            ..Default::default()
        })
        .unwrap(),
        publisher: publisher.clone(),
        media_stream: Arc::new(
            crate::infrastructure::media::webm_stream::LiveWebmStream::new(
                VIDEO_DEFAULT_WIDTH,
                VIDEO_DEFAULT_HEIGHT,
            ),
        ),
        stop: Arc::new(AtomicBool::new(false)),
        media: BroadcastMediaSource::LocalFile {
            path: path.to_string_lossy().into_owned(),
            codec: Some("mpeg4".into()),
        },
        history: String::new(),
        volume: Arc::new(AtomicU8::new(100)),
        position: Arc::new(AtomicU64::new(0_f64.to_bits())),
        offset: 0.0,
        segment: None,
        continuity: Arc::new(Mutex::new(VideoRtpContinuity::new(VIDEO_DEFAULT_FPS))),
        video_bitrate_kbps: VIDEO_DEFAULT_BITRATE_KBPS,
        adaptation: Adaptation::new().unwrap(),
        feedback,
        feedback_epoch: epoch,
        last_replacement: Instant::now(),
    };
    runtime.launch().await.unwrap();
    (directory, runtime, capture, peer)
}
async fn check_bitrate(
    runtime: &mut Runtime,
    capture: &MediaCapture,
) -> (
    Arc<dyn webrtc::media_stream::track_remote::TrackRemote>,
    u32,
    streamforge_rs::ffmpeg::ResourceSnapshot,
) {
    assert!(keyframe(&video(runtime).await));
    let original_bytes = sample_encoded_bytes(runtime).await;
    let (track, ssrc) = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let found = {
                let c = capture.lock().unwrap();
                c.video_track
                    .clone()
                    .zip(c.video.last().map(|p| p.header.ssrc))
            };
            if let Some(value) = found {
                break value;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let before = runtime.ffmpeg.resources();
    assert_eq!(before.admitted_operation_permits, 2);
    video(runtime).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (last, captured_before) = {
        let c = capture.lock().unwrap();
        (c.video.last().unwrap().clone(), c.video.len())
    };
    // Use elapsed local cooldown time without sleeping through five seconds of media.
    runtime.last_replacement = Instant::now().checked_sub(REPLACEMENT_INTERVAL).unwrap();
    track
        .write_rtcp(vec![Box::new(ReceiverEstimatedMaximumBitrate {
            sender_ssrc: 9,
            bitrate: 128_000.0,
            ssrcs: vec![ssrc],
        })])
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            runtime.adapt().await.unwrap();
            if runtime.video_bitrate_kbps == 128 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("REMB reached production encoder");
    let next = video(runtime).await;
    assert!(keyframe(&next));
    let next = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(packet) = capture.lock().unwrap().video.get(captured_before).cloned() {
                break packet;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(next.header.ssrc, last.header.ssrc);
    assert_eq!(
        next.header.sequence_number,
        last.header.sequence_number.wrapping_add(1)
    );
    assert!(next.header.timestamp.wrapping_sub(last.header.timestamp) < 90_000);
    let reduced_bytes = sample_encoded_bytes(runtime).await;
    assert!(
        reduced_bytes < original_bytes,
        "generated-motion byte rate did not fall: before={original_bytes}, after={reduced_bytes}"
    );
    let replaced = runtime.ffmpeg.resources();
    assert_eq!(replaced.admitted_operation_permits, 2);
    assert!(replaced.started >= before.started + 2);
    assert!(replaced.reaped >= before.reaped + 2);
    (track, ssrc, replaced)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rtcp_changes_real_encoder_preserves_rtp_and_joins_replacements() {
    tokio::time::timeout(Duration::from_secs(45), async {
        let (_directory, mut runtime, capture, peer) = setup().await;
        let publisher = runtime.publisher.clone();
        let (track, ssrc, replaced) = check_bitrate(&mut runtime, &capture).await;
        // Repeated PLI inside the shared replacement cooldown must not restart again.
        track
            .write_rtcp(vec![Box::new(PictureLossIndication {
                sender_ssrc: 9,
                media_ssrc: ssrc,
            })])
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        runtime.adapt().await.unwrap();
        assert_eq!(runtime.ffmpeg.resources().started, replaced.started);
        runtime.last_replacement = Instant::now().checked_sub(REPLACEMENT_INTERVAL).unwrap();
        track
            .write_rtcp(vec![Box::new(PictureLossIndication {
                sender_ssrc: 9,
                media_ssrc: ssrc,
            })])
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                runtime.adapt().await.unwrap();
                if runtime.ffmpeg.resources().started > replaced.started {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("PLI replaced actual encoder");
        assert!(keyframe(&video(&mut runtime).await));
        assert_eq!(runtime.video_bitrate_kbps, 128);
        // Lag, stale membership and paused feedback cannot restart an encoder.
        let (events, receiver) = broadcast::channel(2);
        runtime.feedback = receiver;
        runtime.last_replacement = Instant::now().checked_sub(REPLACEMENT_INTERVAL).unwrap();
        for _ in 0..8 {
            events
                .send(FeedbackEvent {
                    viewer_id: 1,
                    track: streamforge_rs::webrtc::Track::Video,
                    kind: streamforge_rs::webrtc::feedback::FeedbackKind::Pli,
                })
                .unwrap_or_else(|_| panic!("fixture feedback subscriber closed"));
        }
        let started = runtime.ffmpeg.resources().started;
        runtime.adapt().await.unwrap();
        assert_eq!(runtime.ffmpeg.resources().started, started);
        publisher.remove_viewer(1).await;
        events
            .send(FeedbackEvent {
                viewer_id: 1,
                track: streamforge_rs::webrtc::Track::Video,
                kind: streamforge_rs::webrtc::feedback::FeedbackKind::Pli,
            })
            .unwrap_or_else(|_| panic!("fixture feedback subscriber closed"));
        runtime.adapt().await.unwrap();
        assert_eq!(runtime.feedback_epoch, publisher.feedback_membership().0);
        assert_eq!(runtime.ffmpeg.resources().started, started);
        runtime.close_segment().await;
        events
            .send(FeedbackEvent {
                viewer_id: 1,
                track: streamforge_rs::webrtc::Track::Video,
                kind: streamforge_rs::webrtc::feedback::FeedbackKind::Pli,
            })
            .unwrap_or_else(|_| panic!("fixture feedback subscriber closed"));
        runtime.adapt().await.unwrap();
        assert!(runtime.segment.is_none());
        // Closed command owner and cancellation join cleanup without touching other viewers.
        runtime.stop.store(true, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel(1);
        drop(tx);
        runtime.run(rx).await;
        peer.close().await.unwrap();
        publisher.close_all().await;
        assert_eq!(publisher.viewer_count().await, 0);
        let resources = runtime.ffmpeg.resources();
        assert_eq!(resources.admitted_operation_permits, 0);
        assert_eq!(resources.owned_child_handles, 0);
        assert_eq!(resources.reaping_unconfirmed, 0);
    })
    .await
    .expect("bounded media fixture");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encoder_admission_failure_closes_old_segment_and_leaves_no_children() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let (_directory, mut runtime, _capture, peer) = setup().await;
        let previous_pool = runtime.ffmpeg.clone();
        runtime.ffmpeg = streamforge_rs::ffmpeg::Ffmpeg::new(streamforge_rs::ffmpeg::Config {
            processes: 1,
            ..Default::default()
        })
        .unwrap();
        let (events, receiver) = broadcast::channel(2);
        runtime.feedback = receiver;
        runtime.last_replacement = Instant::now().checked_sub(REPLACEMENT_INTERVAL).unwrap();
        assert!(
            events
                .send(FeedbackEvent {
                    viewer_id: 1,
                    track: streamforge_rs::webrtc::Track::Video,
                    kind: streamforge_rs::webrtc::feedback::FeedbackKind::Pli
                })
                .is_ok()
        );
        assert!(
            runtime.adapt().await.is_err(),
            "both replacement and bounded rollback must report exhausted admission"
        );
        assert!(runtime.segment.is_none());
        assert_eq!(previous_pool.resources().admitted_operation_permits, 0);
        assert_eq!(previous_pool.resources().owned_child_handles, 0);
        assert_eq!(previous_pool.resources().reaping_unconfirmed, 0);
        assert_eq!(runtime.ffmpeg.resources().admitted_operation_permits, 0);
        peer.close().await.unwrap();
        runtime.publisher.close_all().await;
    })
    .await
    .expect("bounded failure fixture");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_live_encoder_joins_children_and_drops_feedback_subscription() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let (_directory, mut runtime, _capture, peer) = setup().await;
        let observer = runtime.ffmpeg.clone();
        let publisher = runtime.publisher.clone();
        let stop = runtime.stop.clone();
        let (tx, rx) = mpsc::channel(1);
        let worker = tokio::spawn(async move {
            runtime.run(rx).await;
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.store(true, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(5), worker)
            .await
            .unwrap()
            .unwrap();
        drop(tx);
        peer.close().await.unwrap();
        publisher.close_all().await;
        assert_eq!(observer.resources().admitted_operation_permits, 0);
        assert_eq!(observer.resources().owned_child_handles, 0);
        assert_eq!(observer.resources().reaping_unconfirmed, 0);
    })
    .await
    .expect("bounded cancellation fixture");
}
