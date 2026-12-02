use std::time::Duration;

use soundbot_server::domain::torrent::engine::TorrentEngine;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::shared::pagination::Pagination;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const GODFATHER_MAGNET: &str = "magnet:?xt=urn:btih:55db73f1684502b45e934b749fefc94acbc523bb&dn=Trilogia+-+O+Poderoso+Chef%C3%A3o+720p+%281972%2C+1974+e+1990%29+Dual+%C3%81udio+BluRay+5.1+--+By+-+Lucas+Firmo&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337%2Fannounce&tr=udp%3A%2F%2Ftracker.ccc.de%3A80%2Fannounce&tr=udp%3A%2F%2Ftracker.coppersurfer.tk%3A6969%2Fannounce&tr=udp%3A%2F%2F9.rarbg.com%3A2740%2Fannounce&tr=udp%3A%2F%2F9.rarbg.me%3A2790%2Fannounce&tr=udp%3A%2F%2Fexplodie.org%3A6969%2Fannounce";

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
