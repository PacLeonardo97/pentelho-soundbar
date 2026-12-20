//! Exercise Soundbar's `TorrentEngine` backed by Streamforge's progressive engine,
//! destination policy, and HTTP Range bridge.
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use streamforge_rs::torrent::LocalSeed;
use streamforge_rs::torrent::policy::{Destination, NetworkPolicy, Traffic};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::TorrentEngine;
use crate::infrastructure::db::Database;
use crate::shared::pagination::Pagination;

async fn http_range_get(address: &str, path: &str, start: usize, end: usize) -> Vec<u8> {
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket
        .write_all(
            format!(
                "GET /{path} HTTP/1.1\r\nHost: {address}\r\nRange: bytes={start}-{end}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    socket.read_to_end(&mut response).await.unwrap();
    response
}

async fn assert_bridge_closed(address: &str, capability_path: &str) {
    if let Ok(mut after_socket) = TcpStream::connect(address).await {
        let _ = after_socket
            .write_all(
                format!(
                    "GET /{capability_path} HTTP/1.1\r\nHost: {address}\r\nRange: bytes=0-7\r\n\r\n"
                )
                .as_bytes(),
            )
            .await;
        let mut after_response = Vec::new();
        let _ = tokio::time::timeout(
            Duration::from_millis(200),
            after_socket.read_to_end(&mut after_response),
        )
        .await;
        assert!(
            !after_response.starts_with(b"HTTP/1.1 206"),
            "bridge capability path remained served after shutdown"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn soundbar_torrent_engine_serves_progressive_ranges_and_enforces_destination_policy() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("generated.mp4");
    let bytes: Vec<u8> = (0..65_536)
        .map(|index| u8::try_from((index * 31 + 7) % 251).unwrap())
        .collect();
    tokio::fs::write(&input, &bytes).await.unwrap();

    let seed = LocalSeed::start(&input, Some(16_384)).await.unwrap();
    let seed_addr = seed.address();

    // 1. Default production TorrentEngine must deny unauthorized loopback peers BEFORE TCP I/O.
    let victim_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let victim_addr = victim_listener.local_addr().unwrap();
    let default_engine = TorrentEngine::new(Database::open_in_memory().unwrap());
    let denied = default_engine
        .open_http_stream_with_peers(seed.magnet(), Some(0), vec![victim_addr])
        .await;
    assert!(
        denied.is_err(),
        "default TorrentEngine must reject unauthorized loopback initial peer"
    );
    let victim_touched = tokio::time::timeout(Duration::from_millis(200), victim_listener.accept())
        .await
        .is_ok();
    assert!(
        !victim_touched,
        "unauthorized loopback peer must not receive TCP I/O"
    );

    // 2. Explicitly pinned local fixture resolves metadata, streams HTTP Range 206/416, reports
    //    telemetry, and shuts down cleanly.
    let policy =
        Arc::new(NetworkPolicy::pinned([Destination::new(seed_addr, Traffic::PeerTcp)]).unwrap());
    let engine = TorrentEngine::new(Database::open_in_memory().unwrap())
        .with_destination_policy(policy, false);

    let resolved = engine
        .resolve_magnet_live_with_peers(
            seed.magnet(),
            vec![seed_addr],
            Pagination {
                page: 1,
                limit: 20,
                offset: 0,
            },
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert_eq!(resolved.metadata_status, "resolved");
    assert_eq!(resolved.files.data.len(), 1);
    assert_eq!(resolved.files.data[0].size_bytes, bytes.len() as u64);

    let stream = engine
        .open_http_stream_with_peers(seed.magnet(), Some(0), vec![seed_addr])
        .await
        .unwrap();
    let (address, path) = stream
        .url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();

    let response = http_range_get(address, path, 128, 383).await;
    assert!(response.starts_with(b"HTTP/1.1 206"));
    let offset = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert_eq!(response[offset..], bytes[128..384]);

    let metrics = stream.metrics();
    assert!(metrics.received_bytes >= 256);
    assert_eq!(stream.read_position(), 384);

    // Global engine resource accounting: resolve + open_http_stream share ONE engine instance.
    let res = engine
        .engine_resources()
        .expect("shared progressive engine must be initialized");
    assert_eq!(res.session_limit, 4);
    assert_eq!(res.logical_payload_limit_bytes, 64 * 1024 * 1024);
    assert_eq!(res.admitted_sessions, 1);

    // Reading through EOF advances read_position to file_size; contiguous playable_bytes
    // from EOF must be 0 even while cache_bytes (retained_bytes) > 0 — never inflated!
    let tail_resp = http_range_get(address, path, bytes.len() - 256, bytes.len() - 1).await;
    assert!(tail_resp.starts_with(b"HTTP/1.1 206"));
    assert_eq!(stream.read_position(), bytes.len() as u64);

    let eof_metrics = stream.metrics();
    assert!(eof_metrics.received_bytes >= 256);
    assert_eq!(
        eof_metrics.buffer_bytes, 0,
        "buffer_bytes at EOF must be 0 and never inflated by received or retained bytes"
    );
    assert!(eof_metrics.buffer_bytes <= eof_metrics.cache_bytes);

    let endpoint = stream.bridge_endpoint();
    assert!(endpoint.is_active());

    let address = address.to_owned();
    let capability_path = path.to_owned();
    stream.shutdown().await;
    assert!(!endpoint.is_active());
    assert_bridge_closed(&address, &capability_path).await;

    seed.stop().await;
}

#[tokio::test]
async fn sqlite_dht_adapter_preserves_four_public_routers_and_tracks_responsive_metrics() {
    use streamforge_rs::CancellationToken;
    use streamforge_rs::torrent::dht::{DEFAULT_BOOTSTRAP_ROUTERS, DhtDiscoverySnapshot};

    let db = Database::open_in_memory().expect("db");
    let engine = TorrentEngine::new(db);
    let cancel = CancellationToken::new();

    // Even with an empty SQLite dht_nodes table, public contacts always resolve the 4 standard routers.
    let contacts = engine
        .build_dht_contacts()
        .expect("empty SQLite still builds DHT contacts");
    let plan = contacts
        .resolve_bootstrap(true, &[], &cancel)
        .await
        .expect("empty SQLite public bootstrap");
    assert_eq!(plan.configured_routers, 4);
    for router in DEFAULT_BOOTSTRAP_ROUTERS {
        assert!(plan.addrs.contains(&router.to_owned()));
    }

    // Adding a persisted SQLite node combines it with the 4 standard routers without replacing them.
    assert!(engine.record_dht_node("8.8.8.8", 6881, "dht").unwrap());
    let plan = contacts
        .resolve_bootstrap(true, &[], &cancel)
        .await
        .expect("combined SQLite public bootstrap");
    assert_eq!(plan.configured_routers, 4);
    assert_eq!(plan.restored_contacts, 1);
    assert!(plan.addrs.contains(&"8.8.8.8:6881".to_owned()));
    for router in DEFAULT_BOOTSTRAP_ROUTERS {
        assert!(plan.addrs.contains(&router.to_owned()));
    }

    // Observability differentiates known routing-table nodes from genuinely responsive nodes.
    engine.sync_dht_metrics(DhtDiscoverySnapshot {
        configured_routers: 4,
        additional_contacts: 0,
        restored_contacts: 1,
        discarded_contacts: 2,
        routing_table_v4: 18,
        routing_table_v6: 4,
        responsive_nodes: 11,
        questionable_nodes: 9,
        bad_nodes: 2,
        outstanding_requests: 3,
    });
    let m = engine.dht_metrics();
    assert_eq!(m.configured_routers, 4);
    assert_eq!(m.restored_nodes, 1);
    assert_eq!(m.discarded_nodes, 2);
    assert_eq!(m.known_nodes, 22);
    assert_eq!(m.responsive_nodes, 11);
    assert_eq!(m.available_nodes, 11);
    assert_eq!(m.questionable_nodes, 9);
    assert_eq!(m.bad_nodes, 2);

    // Graceful shutdown clears shared engine cleanly without error.
    engine.shutdown().await;
    assert!(engine.engine_resources().is_none());
}
