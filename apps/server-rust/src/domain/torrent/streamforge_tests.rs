//! Exercise the actual application reader adapter through the library bridge.
use super::ManagedRangeSource;
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, Session, SessionOptions, create_torrent,
    spawn_utils::BlockingSpawner,
};
use std::sync::Arc;
use streamforge_rs::torrent::http::{Bridge, Config};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

#[tokio::test]
async fn managed_torrent_reader_serves_exact_ranges_and_joins_cleanup() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("generated.bin");
    let bytes: Vec<u8> = (0..16_384)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect();
    tokio::fs::write(&input, &bytes).await.unwrap();
    let metadata = create_torrent(
        &input,
        CreateTorrentOptions::default(),
        &BlockingSpawner::new(1),
    )
    .await
    .unwrap();
    let session = Session::new_with_opts(
        directory.path().to_owned(),
        SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            ..SessionOptions::default()
        },
    )
    .await
    .unwrap();
    let handle = session
        .add_torrent(
            AddTorrent::from_bytes(metadata.as_bytes().unwrap()),
            Some(AddTorrentOptions {
                overwrite: true,
                ..AddTorrentOptions::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    handle.wait_until_initialized().await.unwrap();
    let source = ManagedRangeSource {
        handle,
        index: 0,
        length: u64::try_from(bytes.len()).unwrap(),
    };
    let bridge = Bridge::start(Arc::new(source), Config::default())
        .await
        .unwrap();
    let (address, path) = bridge
        .url()
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut socket = TcpStream::connect(address).await.unwrap();
    socket
        .write_all(
            format!("GET /{path} HTTP/1.1\r\nHost: {address}\r\nRange: bytes=128-191\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    socket.read_to_end(&mut response).await.unwrap();
    assert!(response.starts_with(b"HTTP/1.1 206"));
    let offset = response
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .unwrap()
        + 4;
    assert_eq!(response[offset..], bytes[128..192]);
    let address = address.to_owned();
    bridge.shutdown().await.unwrap();
    let after_shutdown = TcpStream::connect(&address).await;
    if let Ok(socket) = &after_shutdown {
        eprintln!(
            "post-shutdown TCP connection local={:?} peer={:?}",
            socket.local_addr(),
            socket.peer_addr()
        );
        #[cfg(target_os = "macos")]
        {
            let port = address.rsplit(':').next().unwrap();
            let observed = tokio::process::Command::new("lsof")
                .args(["-nP", "-a", &format!("-iTCP:{port}"), "-sTCP:LISTEN"])
                .kill_on_drop(true)
                .output()
                .await;
            if let Ok(output) = observed {
                eprintln!(
                    "post-shutdown listener owners: {}",
                    String::from_utf8_lossy(&output.stdout)
                );
            }
        }
    }
    assert!(
        after_shutdown.is_err(),
        "bridge address remained connectable after shutdown"
    );
    session.stop().await;
}
