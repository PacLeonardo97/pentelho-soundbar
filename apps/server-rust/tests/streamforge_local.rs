//! Real local consumer validation. No credentials, public swarm, STUN or `TeamSpeak` server.
use rtc::rtp_transceiver::rtp_sender::RtpCodecKind;
use soundbot_server::{
    domain::video::rtp_continuity::{RtpTrackKind, VideoRtpContinuity},
    infrastructure::{
        audio_probe::inspect_audio,
        teamspeak::webrtc_publisher::{IceConfig, WebRtcPublisher},
        video_probe::{generate_thumbnail, probe_video},
    },
};
use std::{
    collections::HashSet,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use streamforge_rs::{
    CancellationToken, Error, Reader,
    ffmpeg::{AudioCodec, Config, Container, Encode, Ffmpeg, RtpEncode, RtpTarget, VideoCodec},
    torrent::{
        Config as TorrentConfig, Engine,
        http::{Bridge, TorrentFile},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
};
use webrtc::{
    media_stream::track_remote::{TrackRemote, TrackRemoteEvent},
    peer_connection::{
        MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler,
        RTCIceGatheringState, RTCPeerConnectionState, RTCSessionDescription,
    },
};

async fn media(path: &Path, audio_only: bool) {
    let mut command = tokio::process::Command::new("ffmpeg");
    command.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
    ]);
    if !audio_only {
        command.args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x48:rate=10",
            "-c:v",
            "libvpx",
            "-b:v",
            "100k",
        ]);
    }
    command.args(["-t", "2.2", "-threads", "1"]);
    if audio_only {
        command.args(["-c:a", "pcm_s16le", "-ac", "2"]);
    } else {
        command.args(["-c:a", "libopus"]);
    }
    assert!(
        command
            .arg(path)
            .kill_on_drop(true)
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
}
fn encode() -> Encode {
    Encode {
        video: VideoCodec::Vp8,
        audio: AudioCodec::Opus,
        container: Container::Webm,
        seek: Some(Duration::from_millis(200)),
        duration: Some(Duration::from_millis(500)),
        threads: Some(1),
        video_bitrate: Some(100_000),
        volume: Some(0.5),
    }
}

#[tokio::test]
async fn consumer_metadata_jpeg_pcm_transcoding_concurrency_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("legal.webm");
    let audio = dir.path().join("legal.wav");
    media(&video, false).await;
    media(&audio, true).await;
    let start = Instant::now();
    let (sound, info) = tokio::join!(inspect_audio(&audio, 10), probe_video(&video));
    assert_eq!(sound.unwrap().duration_ms, 2200);
    assert_eq!(info.unwrap().width, Some(64));
    let thumb = dir.path().join("legal.jpg");
    generate_thumbnail(&video, &thumb).await.unwrap();
    let bytes = tokio::fs::read(&thumb).await.unwrap();
    assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]));
    let api = Ffmpeg::new(Config::default()).unwrap();
    let token = CancellationToken::new();
    let pcm = api
        .pcm(&audio, Duration::from_millis(100), 2, 48_000, &token)
        .await
        .unwrap();
    assert_eq!(pcm.len(), 19_200);
    let muted = soundbot_server::domain::audio::pcm::apply_pcm_volume(&pcm, 0);
    assert!(muted.iter().all(|byte| *byte == 0));
    let output = dir.path().join("converted.webm");
    let options = encode();
    let (first, second) = tokio::join!(
        api.convert(&video, &output, &options, &token),
        api.convert(&video, &output, &options, &token)
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
    let error = if first.is_err() { first } else { second };
    assert!(
        matches!(error, Err(Error::Io(ref e)) if e.kind() == std::io::ErrorKind::AlreadyExists)
    );
    let metadata = api.probe(&output, &token).await.unwrap();
    assert!(metadata.duration.unwrap() < Duration::from_secs(1));
    let preserved = tokio::fs::read(&output).await.unwrap();
    assert!(
        api.convert(&video, &output, &options, &token)
            .await
            .is_err()
    );
    assert_eq!(tokio::fs::read(&output).await.unwrap(), preserved);
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        api.pcm(&audio, Duration::from_secs(1), 2, 48_000, &cancelled)
            .await,
        Err(Error::Cancelled)
    ));
    let limited = Ffmpeg::new(Config {
        stdout_bytes: 16,
        ..Config::default()
    })
    .unwrap();
    assert!(matches!(
        limited
            .pcm(&audio, Duration::from_secs(1), 2, 48_000, &token)
            .await,
        Err(Error::Exhausted(_))
    ));
    let timed = Ffmpeg::new(Config {
        timeout: Duration::from_nanos(1),
        ..Config::default()
    })
    .unwrap();
    assert!(matches!(
        timed.probe(&video, &token).await,
        Err(Error::Timeout)
    ));
    assert!(
        tokio::fs::read_dir(dir.path())
            .await
            .unwrap()
            .next_entry()
            .await
            .unwrap()
            .is_some()
    );
    let logical = owned_fixture_disk_bytes(dir.path()).await;
    eprintln!(
        "consumer_media elapsed_ms={} retained_fixture_file_bytes={logical}",
        start.elapsed().as_millis()
    );
}

struct ReceiverEvents {
    connected: tokio::sync::mpsc::Sender<()>,
    id: u64,
    packets: tokio::sync::mpsc::Sender<(u64, bool, Instant)>,
    gathered: tokio::sync::mpsc::Sender<()>,
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for ReceiverEvents {
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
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
        let tx = self.packets.clone();
        let id = self.id;
        tokio::spawn(async move {
            let audio = track.kind().await == RtpCodecKind::Audio;
            while let Some(event) = track.poll().await {
                if let TrackRemoteEvent::OnRtpPacket(packet) = event {
                    assert!(!packet.payload.is_empty());
                    tx.send((id, audio, Instant::now())).await.unwrap();
                    break;
                }
            }
        });
    }
}

async fn connect(
    publisher: &WebRtcPublisher,
    id: u64,
    tx: tokio::sync::mpsc::Sender<(u64, bool, Instant)>,
) -> Arc<dyn PeerConnection> {
    let mut media = MediaEngine::default();
    media.register_default_codecs().unwrap();
    let (gathered_tx, mut gathered) = tokio::sync::mpsc::channel(1);
    let (connected, mut connected_rx) = tokio::sync::mpsc::channel(1);
    let receiver = Box::pin(
        PeerConnectionBuilder::new()
            .with_media_engine(media)
            .with_handler(Arc::new(ReceiverEvents {
                id,
                packets: tx,
                gathered: gathered_tx,
                connected,
            }))
            .with_udp_addrs(vec!["0.0.0.0:0"])
            .build(),
    )
    .await
    .unwrap();
    let offer = publisher.create_offer_for_viewer(id).await.unwrap();
    assert!(offer.find("m=audio").unwrap() < offer.find("m=video").unwrap());
    assert!(offer.contains("a=sendonly"));
    assert!(offer.contains("soundbot-screen"));
    receiver
        .set_remote_description(RTCSessionDescription::offer(offer).unwrap())
        .await
        .unwrap();
    let answer = receiver.create_answer(None).await.unwrap();
    receiver.set_local_description(answer).await.unwrap();
    gathered.recv().await;
    publisher
        .set_remote_answer(id, receiver.local_description().await.unwrap().sdp)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), connected_rx.recv())
        .await
        .expect("DTLS deadline")
        .expect("DTLS connected");
    Arc::new(receiver)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_encoded_audio_video_reach_two_consumer_viewers() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("legal.webm"); media(&path, false).await;
        let publisher = Arc::new(WebRtcPublisher::new(IceConfig { stun_url: String::new(), turn_url: String::new(), turn_username: String::new(), turn_password: String::new() }));
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let start = Instant::now();
        let first = connect(&publisher, 1, tx.clone()).await;
        let second = connect(&publisher, 2, tx).await;
        let startup = start.elapsed();
        assert_eq!(publisher.viewer_count().await, 2);
        let audio = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let video = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let options = RtpEncode { video: Some(RtpTarget {address: video.local_addr().unwrap(), payload_type: 96}), audio: Some(RtpTarget {address: audio.local_addr().unwrap(), payload_type: 111}), seek: None, duration: Some(Duration::from_secs(1)), volume: Some(0.5), threads: 1, video_bitrate: 100_000, realtime: true };
        let cancel = CancellationToken::new();
        let mut workers = Vec::new();
        for (socket, kind) in [(video, RtpTrackKind::Video), (audio, RtpTrackKind::Audio)] {
            let publisher = Arc::clone(&publisher); let token = cancel.clone();
            workers.push(tokio::spawn(async move {
                let mut buffer = [0u8; 2048]; let mut continuity = VideoRtpContinuity::new(10);
                loop {
                    let count = tokio::select! { () = token.cancelled() => break, count = socket.recv(&mut buffer) => count.unwrap() };
                    let packet = continuity.rewrite_packet(kind, &buffer[..count]);
                    assert_ne!(packet, [] as [u8; 0]);
                    match kind { RtpTrackKind::Video => publisher.write_video_rtp(&packet).await.unwrap(), RtpTrackKind::Audio => publisher.write_audio_rtp(&packet).await.unwrap() }
                }
            }));
        }
        let api = Ffmpeg::new(Config::default()).unwrap(); let token = cancel.clone();
        let encode = tokio::spawn(async move {api.rtp(&path, &options, &token).await});
        let mut received = HashSet::new(); let mut audio_at = None; let mut video_at = None;
        while received.len() < 4 {
            let (id, audio, at) = rx.recv().await.unwrap(); received.insert((id, audio));
            if id == 1 { if audio { audio_at = Some(at); } else { video_at = Some(at); } }
        }
        eprintln!("consumer_webrtc startup_ms={} first_track_arrival_delta_ms={}", startup.as_millis(), audio_at.unwrap().max(video_at.unwrap()).duration_since(audio_at.unwrap().min(video_at.unwrap())).as_millis());
        cancel.cancel();
        let result = encode.await.unwrap(); assert!(result.is_ok() || matches!(result, Err(Error::Cancelled)));
        for worker in workers { worker.await.unwrap(); }
        first.close().await.unwrap(); second.close().await.unwrap(); publisher.close_all().await;
        assert_eq!(publisher.viewer_count().await, 0);
        // A reusable application publisher can start a new session after stop.
        publisher.create_offer_for_viewer(3).await.unwrap();
        publisher.close_all().await; assert_eq!(publisher.viewer_count().await, 0);
    }).await.unwrap();
}

async fn request(url: &str, method: &str, range: Option<&str>) -> (u16, Vec<u8>) {
    let (authority, path) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut socket = TcpStream::connect(authority).await.unwrap();
    let range = range.map_or_else(String::new, |value| format!("Range: {value}\r\n"));
    socket
        .write_all(
            format!(
                "{method} /{path} HTTP/1.1\r\nHost: {authority}\r\n{range}Connection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut bytes = Vec::new();
    socket.read_to_end(&mut bytes).await.unwrap();
    let split = bytes.windows(4).position(|p| p == b"\r\n\r\n").unwrap();
    let status = std::str::from_utf8(&bytes[..split])
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, bytes[split + 4..].to_vec())
}

async fn assert_bridge_closed(address: &str, mut inflight: TcpStream) {
    // 1. Prove active request tasks were terminated by Bridge::shutdown():
    //    the in-flight socket must reach EOF or connection reset promptly.
    let mut buf = [0u8; 64];
    let closed_result = tokio::time::timeout(Duration::from_secs(2), inflight.read(&mut buf))
        .await
        .expect("in-flight bridge connection must close promptly after Bridge::shutdown()");
    match closed_result {
        Ok(0) => {}
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
            ) => {}
        other => panic!("expected in-flight bridge connection to close cleanly, got {other:?}"),
    }
    drop(inflight);

    // 2. Prove the original TcpListener socket was released by the OS kernel:
    //    binding the exact loopback address must succeed (EADDRINUSE if still listening).
    let target_addr: SocketAddr = address.parse().expect("valid bridge socket address");
    let probe_listener = tokio::net::TcpListener::bind(target_addr)
        .await
        .expect("original bridge listener must be closed after Bridge::shutdown()");
    drop(probe_listener);

    // 3. Prove connecting from a guaranteed distinct local port is refused,
    //    mathematically preventing Linux TCP simultaneous-open self-connect.
    let client_socket = loop {
        let candidate = tokio::net::TcpSocket::new_v4().expect("create ipv4 tcp socket");
        candidate
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .expect("bind distinct ephemeral local port");
        if candidate.local_addr().expect("local addr") != target_addr {
            break candidate;
        }
    };
    let err = client_socket
        .connect(target_addr)
        .await
        .expect_err("connecting to closed bridge address must fail");
    assert_eq!(
        err.kind(),
        std::io::ErrorKind::ConnectionRefused,
        "expected ConnectionRefused on closed bridge address, got {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trackerless_metadata_progressive_ranges_seek_and_cleanup() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let dir = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..256 * 1024)
            .map(|index| u8::try_from(index % 251).unwrap())
            .collect();
        let (seed, magnet, path) = local_seed(dir.path(), &data).await;
        let engine = Engine::new(TorrentConfig {
            memory_bytes: 2 * 1024 * 1024,
            sessions: 1,
            public_discovery: false,
            ..Default::default()
        })
        .unwrap();
        let cancel = CancellationToken::new();
        let start = Instant::now();
        let torrent = Arc::new(
            engine
                .open_magnet(&magnet, vec![seed.listen_addr().unwrap()], &cancel)
                .await
                .unwrap(),
        );
        assert_eq!(
            torrent.files()[0].length,
            u64::try_from(data.len()).unwrap()
        );
        assert!(engine.reserved_bytes() <= 2 * 1024 * 1024);
        assert!(
            engine
                .open_magnet(&magnet, vec![seed.listen_addr().unwrap()], &cancel)
                .await
                .is_err()
        );
        let bridge = Bridge::start(
            Arc::new(TorrentFile::new(Arc::clone(&torrent), 0).unwrap()),
            streamforge_rs::torrent::http::Config::default(),
        )
        .await
        .unwrap();
        let (status, body) = request(bridge.url(), "GET", Some("bytes=128-383")).await;
        assert_eq!(status, 206);
        assert_eq!(body, data[128..384]);
        let seek_start = Instant::now();
        let Reader::Seekable(mut reader) = torrent.open_reader(0).await.unwrap() else {
            panic!("seekable torrent")
        };
        reader
            .seek(std::io::SeekFrom::Start(196_608))
            .await
            .unwrap();
        let mut last = [0; 64];
        reader.read_exact(&mut last).await.unwrap();
        assert_eq!(last, data[196_608..196_672]);
        drop(reader);
        let seek_latency = seek_start.elapsed();
        let (a, b) = tokio::join!(
            request(bridge.url(), "GET", Some("bytes=-64")),
            request(bridge.url(), "HEAD", None)
        );
        assert_eq!(a, (206, data[data.len() - 64..].to_vec()));
        assert_eq!(b, (200, Vec::new()));
        assert_eq!(
            request(bridge.url(), "GET", Some("bytes=999999-")).await.0,
            416
        );
        let transfer_start = Instant::now();
        let complete = request(bridge.url(), "GET", None).await;
        assert_eq!(complete, (200, data.clone()));
        let throughput =
            f64::from(u32::try_from(data.len()).unwrap()) / transfer_start.elapsed().as_secs_f64();
        eprintln!("consumer_torrent_full_get_bytes_per_second={throughput:.0}");
        let bridge_url = bridge.url().to_owned();
        let address = bridge_url
            .strip_prefix("http://")
            .unwrap()
            .split('/')
            .next()
            .unwrap()
            .to_owned();
        let mut inflight = TcpStream::connect(&address).await.unwrap();
        inflight.write_all(b"GET /").await.unwrap();
        bridge.shutdown().await.unwrap();
        assert_bridge_closed(&address, inflight).await;
        eprintln!(
            "consumer_torrent startup_and_ranges_ms={} seek_us={} logical_reserved_bytes={}",
            start.elapsed().as_millis(),
            seek_latency.as_micros(),
            engine.reserved_bytes()
        );
        Arc::try_unwrap(torrent).ok().unwrap().shutdown().await;
        seed.stop().await;
        assert_eq!(engine.reserved_bytes(), 0);
        assert_eq!(
            tokio::fs::metadata(&path).await.unwrap().len(),
            u64::try_from(data.len()).unwrap()
        );
    })
    .await
    .unwrap();
}

async fn local_seed(
    directory: &Path,
    data: &[u8],
) -> (Arc<librqbit::Session>, String, std::path::PathBuf) {
    use librqbit::{
        AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerOptions, Session,
        SessionOptions, create_torrent, spawn_utils::BlockingSpawner,
    };
    let path = directory.join("generated.bin");
    tokio::fs::write(&path, data).await.unwrap();
    let metadata = create_torrent(
        &path,
        CreateTorrentOptions {
            piece_length: Some(16_384),
            ..Default::default()
        },
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let magnet = format!("magnet:?xt=urn:btih:{}", metadata.info_hash().as_string());
    let seed = Session::new_with_opts(
        directory.to_owned(),
        SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: Some(ListenerOptions {
                listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                ipv4_only: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let handle = seed
        .add_torrent(
            AddTorrent::from_bytes(metadata.as_bytes().unwrap()),
            Some(AddTorrentOptions {
                overwrite: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    handle.wait_until_initialized().await.unwrap();
    (seed, magnet, path)
}

#[tokio::test]
async fn candidate_notifications_follow_offer_delivery_and_cleanup() {
    let publisher = WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    });
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let offer = publisher
        .create_offer_for_viewer_with_ice(77, Some(sender))
        .await
        .unwrap();
    assert!(offer.contains("a=candidate:"));
    assert!(
        receiver.try_recv().is_err(),
        "Do not signal candidates before the SDP offer"
    );
    publisher.publish_ice_candidates(77).await.unwrap();
    let (id, candidate, mid, index) = receiver.try_recv().unwrap();
    assert_eq!(id, 77);
    assert!(candidate.starts_with("candidate:"));
    assert!(mid.is_some());
    assert!(index.is_some());
    publisher.close_all().await;
    assert_eq!(publisher.viewer_count().await, 0);
}

async fn owned_fixture_disk_bytes(directory: &Path) -> u64 {
    let mut entries = tokio::fs::read_dir(directory).await.unwrap();
    let mut logical = 0;
    #[cfg(unix)]
    let mut allocated = 0;
    while let Some(entry) = entries.next_entry().await.unwrap() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".streamforge-rs-convert-")
        );
        let metadata = entry.metadata().await.unwrap();
        logical += metadata.len();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            allocated += metadata.blocks() * 512;
        }
    }
    #[cfg(unix)]
    eprintln!("consumer_fixture_allocated_file_bytes={allocated}");
    logical
}
