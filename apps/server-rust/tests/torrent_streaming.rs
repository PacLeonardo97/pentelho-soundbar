use std::time::Duration;

use soundbot_server::domain::torrent::engine::TorrentEngine;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::shared::pagination::Pagination;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const GODFATHER_MAGNET: &str = "magnet:?xt=urn:btih:55db73f1684502b45e934b749fefc94acbc523bb&dn=Trilogia+-+O+Poderoso+Chef%C3%A3o+720p+%281972%2C+1974+e+1990%29+Dual+%C3%81udio+BluRay+5.1+--+By+-+Lucas+Firmo&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337%2Fannounce&tr=udp%3A%2F%2Ftracker.ccc.de%3A80%2Fannounce&tr=udp%3A%2F%2Ftracker.coppersurfer.tk%3A6969%2Fannounce&tr=udp%3A%2F%2F9.rarbg.com%3A2740%2Fannounce&tr=udp%3A%2F%2F9.rarbg.me%3A2790%2Fannounce&tr=udp%3A%2F%2Fexplodie.org%3A6969%2Fannounce";
const GREYS_BASE32_MAGNET: &str = "magnet:?xt=urn:btih:h5kyn3m7bqpvmqcwuj3anwyocg4paybc&dn=Greys.Anatomy.S23E06.1080p.x265-ELiTE&xl=838450246&fc=6";

#[test]
fn base32_trackerless_magnet_canonicalizes_to_hex_for_librqbit() {
    let parsed =
        soundbot_server::domain::torrent::magnet::parse_magnet(GREYS_BASE32_MAGNET).expect("parse");
    assert_eq!(parsed.info_hash.len(), 40);
    assert!(parsed.info_hash.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        parsed.display_name.as_deref(),
        Some("Greys.Anatomy.S23E06.1080p.x265-ELiTE")
    );
    let canonical = parsed.canonical_uri();
    assert!(canonical.starts_with(&format!("magnet:?xt=urn:btih:{}", parsed.info_hash)));
    assert!(canonical.contains("&dn=Greys.Anatomy.S23E06.1080p.x265-ELiTE"));
}

#[test]
fn torrent_playback_metrics_serializes_for_frontend_torrent_stats() {
    use soundbot_server::domain::torrent::engine::TorrentPlaybackMetrics;
    use soundbot_server::domain::video::player::VideoPlayerService;

    let player = VideoPlayerService::new(true, 100);
    let metrics = TorrentPlaybackMetrics {
        peers: 6,
        download_bytes_per_second: 1_258_291,
        received_bytes: 19_398_656,
        buffer_bytes: 16_777_216,
        buffer_seconds: Some(12.5),
        temporary_bytes: 39,
        cache_bytes: 16_777_216,
        swarm: "connected".to_owned(),
    };
    player.update_torrent_metrics(Some(metrics));

    let status_json = serde_json::to_value(player.status()).expect("serialize status");
    let torrent = status_json
        .get("torrent")
        .expect("torrent field present on VideoPlaybackStatus");
    assert_eq!(torrent["peers"], 6);
    assert_eq!(torrent["downloadBytesPerSecond"], 1_258_291);
    assert_eq!(torrent["receivedBytes"], 19_398_656);
    assert_eq!(torrent["bufferBytes"], 16_777_216);
    assert_eq!(torrent["bufferSeconds"], 12.5);
    assert_eq!(torrent["temporaryBytes"], 39);
    assert_eq!(torrent["cacheBytes"], 16_777_216);
    assert_eq!(torrent["swarm"], "connected");

    // Stopping clears torrent telemetry cleanly.
    let stopped_json = serde_json::to_value(player.stop()).expect("serialize stopped");
    assert!(stopped_json.get("torrent").is_none());
}

#[test]
fn dht_table_merges_sqlite_nodes_with_standard_bootstrap_routers() {
    let db = Database::open_in_memory().expect("in-memory db");
    let engine = TorrentEngine::new(db);

    assert!(
        engine
            .record_dht_node("1.1.1.1", 6881, "dht")
            .expect("record public")
    );
    assert!(
        !engine
            .record_dht_node("10.0.0.1", 6881, "dht")
            .expect("reject private")
    );

    let addrs = engine.build_bootstrap_addrs();
    assert!(addrs.contains(&"1.1.1.1:6881".to_owned()));
    assert!(addrs.contains(&"router.bittorrent.com:6881".to_owned()));
    assert!(addrs.contains(&"router.utorrent.com:6881".to_owned()));
    assert!(addrs.contains(&"dht.transmissionbt.com:6881".to_owned()));
    assert!(addrs.contains(&"dht.aelitis.com:6881".to_owned()));
}

#[test]
fn dht_bootstrap_list_caps_persisted_sqlite_nodes() {
    let db = Database::open_in_memory().expect("in-memory db");
    let engine = TorrentEngine::new(db);

    for i in 1..=50u8 {
        let ip = format!("8.8.4.{i}");
        assert!(engine.record_dht_node(&ip, 6881, "dht").expect("record"));
    }

    let addrs = engine.build_bootstrap_addrs();
    // 4 standard routers + at most 4 SQLite nodes = 8 max (never 50+ transient peer IPs).
    assert!(
        addrs.len() <= 8,
        "bootstrap list too large: {}",
        addrs.len()
    );
    assert_eq!(addrs[0], "router.bittorrent.com:6881");
}

#[test]
fn godfather_magnet_registers_opportunistically_and_persists_torrent_source() {
    let db = Database::open_in_memory().expect("in-memory db");
    let engine = TorrentEngine::new(db);

    let res = engine
        .resolve_opportunistic(
            GODFATHER_MAGNET,
            Pagination {
                page: 1,
                limit: 20,
                offset: 0,
            },
        )
        .expect("opportunistic resolve");

    assert_eq!(res.info_hash, "55db73f1684502b45e934b749fefc94acbc523bb");
    assert!(res.title.contains("Poderoso"));

    let source = engine
        .register_source(&res.resolution_id, None, None, Some("Trilogia teste"))
        .expect("register source");
    assert_eq!(source.info_hash, "55db73f1684502b45e934b749fefc94acbc523bb");
    assert_eq!(source.magnet, GODFATHER_MAGNET);

    let fetched = engine
        .get_source(&source.id)
        .expect("get source")
        .expect("source exists");
    assert_eq!(fetched.id, source.id);
}

#[tokio::test]
#[ignore = "requires live internet/DHT access for Godfather Trilogy magnet test"]
async fn live_godfather_trilogy_magnet_dht_resolve_and_stream() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("soundbot_server=info")
        .try_init();

    let db = Database::open_in_memory().expect("in-memory db");
    let engine = TorrentEngine::new(db);

    let res = engine
        .resolve_magnet_live(
            GODFATHER_MAGNET,
            Pagination {
                page: 1,
                limit: 20,
                offset: 0,
            },
            Duration::from_secs(30),
        )
        .await
        .expect("resolve magnet live");

    let metrics = engine.dht_metrics();
    eprintln!(
        "RESOLVE: status={} info_hash={} title={:?} files={} dht_discovered={}",
        res.metadata_status,
        res.info_hash,
        res.title,
        res.files.meta.total,
        metrics.discovered_nodes
    );
    for f in &res.files.data {
        eprintln!(
            "  file[{}]: {} ({} MB)",
            f.index,
            f.name,
            f.size_bytes / (1024 * 1024)
        );
    }

    assert_eq!(res.info_hash, "55db73f1684502b45e934b749fefc94acbc523bb");
    assert_eq!(
        res.metadata_status, "resolved",
        "expected live metadata resolution via DHT/trackers"
    );
    assert!(
        !res.files.data.is_empty(),
        "expected video files in Godfather Trilogy torrent"
    );

    let first_idx = res.files.data[0].index;
    let stream = engine
        .open_http_stream(GODFATHER_MAGNET, Some(first_idx))
        .await
        .expect("open http range stream");

    eprintln!(
        "STREAM OPEN: url={} file={} size={} MB",
        stream.url,
        stream.file_name,
        stream.file_size / (1024 * 1024)
    );

    // Request the first 4 KB via HTTP Range to verify live piece download & Range streaming.
    let addr = stream
        .url
        .strip_prefix("http://")
        .and_then(|s| s.split('/').next())
        .expect("host:port");
    let mut tcp = TcpStream::connect(addr)
        .await
        .expect("connect range server");
    tcp.write_all(b"GET /video HTTP/1.1\r\nHost: localhost\r\nRange: bytes=0-4095\r\n\r\n")
        .await
        .expect("send HTTP range request");

    let mut response = Vec::new();
    let read_res = tokio::time::timeout(Duration::from_secs(60), tcp.read_to_end(&mut response))
        .await
        .expect("timeout waiting for first 4KB of torrent video");
    read_res.expect("read HTTP range response");

    // Sync discovered DHT nodes after active swarm session and verify SQLite persistence.
    if let Ok(session) = engine.ensure_session().await {
        let synced = engine.sync_session_dht_to_sqlite(&session);
        eprintln!("DHT NODES SYNCED TO SQLITE: {synced}");
    }

    stream
        .stop_flag
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let header_end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");
    let headers = String::from_utf8_lossy(&response[..header_end]);
    let body = &response[header_end + 4..];
    eprintln!(
        "HTTP RANGE RESPONSE:\n{headers}\nBODY BYTES={} MAGIC={:02x?}",
        body.len(),
        &body[..body.len().min(8)]
    );

    assert!(headers.starts_with("HTTP/1.1 206 Partial Content"));
    assert_eq!(body.len(), 4096);
    // MKV/Matroska EBML header magic bytes: 1a 45 df a3
    assert_eq!(&body[..4], &[0x1a, 0x45, 0xdf, 0xa3]);
}

#[tokio::test]
#[ignore = "requires live internet/DHT + ffmpeg for Godfather Trilogy multi-file RTP streaming test"]
#[allow(clippy::too_many_lines)]
async fn live_godfather_trilogy_multi_file_switch_and_ffmpeg_rtp() {
    use std::process::Stdio;
    use tokio::net::UdpSocket;
    use tokio::process::Command;

    let _ = tracing_subscriber::fmt()
        .with_env_filter("soundbot_server=info,librqbit_dht=error")
        .try_init();

    let db = Database::open_in_memory().expect("in-memory db");
    let engine = TorrentEngine::new(db);

    let res = engine
        .resolve_magnet_live(
            GODFATHER_MAGNET,
            Pagination {
                page: 1,
                limit: 20,
                offset: 0,
            },
            Duration::from_secs(30),
        )
        .await
        .expect("resolve magnet live");
    assert!(
        res.files.data.len() >= 2,
        "expected at least 2 video files in Godfather Trilogy"
    );

    // 1. Open Parte I (first video file) to populate the managed torrent in librqbit.
    let first_idx = res.files.data[0].index;
    let stream1 = engine
        .open_http_stream(GODFATHER_MAGNET, Some(first_idx))
        .await
        .expect("open file 1");
    eprintln!(
        "OPENED FILE 1: idx={first_idx} name={} url={}",
        stream1.file_name, stream1.url
    );

    // 2. Immediately open Parte II (second video file) on the SAME session (tests AlreadyManaged + update_only_files).
    let second_idx = res.files.data[1].index;
    let stream2 = engine
        .open_http_stream(GODFATHER_MAGNET, Some(second_idx))
        .await
        .expect("open file 2");
    eprintln!(
        "OPENED FILE 2: idx={second_idx} name={} url={}",
        stream2.file_name, stream2.url
    );

    // 3. Feed stream2's localhost HTTP Range URL into real ffmpeg -> VP8 RTP + PCM pipe:1 (matching pipeline.rs).
    let rtp_sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind udp");
    let rtp_port = rtp_sock.local_addr().expect("addr").port();

    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-filter_threads",
            "1",
            "-nostdin",
            "-re",
            "-i",
            &stream2.url,
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            "scale=1280:720:force_original_aspect_ratio=decrease:force_divisible_by=2,fps=30",
            "-c:v",
            "libvpx",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-lag-in-frames",
            "0",
            "-auto-alt-ref",
            "0",
            "-error-resilient",
            "1",
            "-threads",
            "2",
            "-b:v",
            "1500k",
            "-maxrate",
            "1875k",
            "-bufsize",
            "1500k",
            "-g",
            "30",
            "-payload_type",
            "96",
            "-f",
            "rtp",
            &format!("rtp://127.0.0.1:{rtp_port}?pkt_size=1200"),
            "-map",
            "0:a:0?",
            "-vn",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-af",
            "aresample=async=1:first_pts=0",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn ffmpeg");

    let mut pcm_stdout = child.stdout.take().expect("pcm stdout");
    let pcm_bytes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pcm_bytes_reader = std::sync::Arc::clone(&pcm_bytes);
    let pcm_task = tokio::spawn(async move {
        let mut pcm_buf = [0u8; 3840];
        while let Ok(n) = pcm_stdout.read(&mut pcm_buf).await {
            if n == 0 {
                break;
            }
            pcm_bytes_reader.fetch_add(n, std::sync::atomic::Ordering::SeqCst);
        }
    });

    let mut buf = [0u8; 2048];
    let mut rtp_packets = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while rtp_packets < 10 && tokio::time::Instant::now() < deadline {
        if let Ok(Ok(n)) =
            tokio::time::timeout(Duration::from_secs(2), rtp_sock.recv(&mut buf)).await
            && n >= 12
            && (buf[1] & 0x7f) == 96
        {
            rtp_packets += 1;
        } else if let Ok(Some(status)) = child.try_wait() {
            let output = child.wait_with_output().await.expect("output");
            panic!(
                "ffmpeg exited early with {status}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    let _ = child.kill().await;
    pcm_task.abort();
    stream1
        .stop_flag
        .store(true, std::sync::atomic::Ordering::SeqCst);
    stream2
        .stop_flag
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let total_pcm = pcm_bytes.load(std::sync::atomic::Ordering::SeqCst);
    eprintln!(
        "RECEIVED {rtp_packets} LIVE VP8 RTP PACKETS + {total_pcm} PCM AUDIO BYTES FROM GODFATHER TORRENT!"
    );
    assert!(
        rtp_packets >= 10,
        "expected >= 10 VP8 RTP packets from torrent stream, got {rtp_packets}"
    );
    assert!(
        total_pcm >= 3840,
        "expected >= 3840 PCM audio bytes from torrent stream, got {total_pcm}"
    );
}

#[tokio::test]
#[ignore = "requires live internet/DHT access for trackerless Base32 magnet test"]
async fn live_base32_trackerless_greys_anatomy_magnet_resolves() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("soundbot_server=info,librqbit_dht=error")
        .try_init();

    let db = Database::open_in_memory().expect("in-memory db");
    let engine = TorrentEngine::new(db);

    let res = engine
        .resolve_magnet_live(
            GREYS_BASE32_MAGNET,
            Pagination {
                page: 1,
                limit: 20,
                offset: 0,
            },
            Duration::from_secs(25),
        )
        .await
        .expect("resolve trackerless base32 magnet");

    eprintln!(
        "GREYS RESOLVE: status={} info_hash={} title={:?} files={}",
        res.metadata_status, res.info_hash, res.title, res.files.meta.total
    );
    for f in &res.files.data {
        eprintln!(
            "  file[{}]: {} ({} MB)",
            f.index,
            f.name,
            f.size_bytes / (1024 * 1024)
        );
    }

    assert_eq!(res.metadata_status, "resolved");
    assert!(!res.files.data.is_empty());
}
