use std::sync::Arc;
use std::time::Duration;

use soundbot_server::infrastructure::teamspeak::webrtc_publisher::{IceConfig, WebRtcPublisher};
use soundbot_server::infrastructure::tls::initialize_crypto_provider;
use webrtc::peer_connection::{
    MediaEngine, PeerConnection as RTCPeerConnection, PeerConnectionBuilder,
    PeerConnectionEventHandler, RTCIceGatheringState, RTCPeerConnectionState,
    RTCSessionDescription,
};

struct GatherEvents {
    gathered: tokio::sync::mpsc::Sender<()>,
    connected: tokio::sync::mpsc::Sender<()>,
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for GatherEvents {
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
}

async fn connect_viewer(
    publisher: &WebRtcPublisher,
) -> (Arc<dyn RTCPeerConnection>, tokio::sync::mpsc::Receiver<()>) {
    let mut media_engine = MediaEngine::default();
    media_engine.register_default_codecs().expect("codecs");
    let (gathered_tx, mut gathered) = tokio::sync::mpsc::channel(1);
    let (connected, connected_rx) = tokio::sync::mpsc::channel(1);
    let viewer = Box::pin(
        PeerConnectionBuilder::new()
            .with_media_engine(media_engine)
            .with_handler(Arc::new(GatherEvents {
                gathered: gathered_tx,
                connected,
            }))
            .with_udp_addrs(vec!["0.0.0.0:0"])
            .build(),
    )
    .await
    .expect("viewer peer");
    let offer = publisher.create_offer_for_viewer(1).await.expect("offer");
    viewer
        .set_remote_description(RTCSessionDescription::offer(offer).expect("parse offer"))
        .await
        .expect("remote offer");
    let answer = viewer.create_answer(None).await.expect("answer");
    viewer
        .set_local_description(answer)
        .await
        .expect("local answer");
    tokio::time::timeout(Duration::from_secs(5), gathered.recv())
        .await
        .expect("gather host ICE candidates");
    let answer = viewer.local_description().await.expect("gathered answer");
    publisher
        .set_remote_answer(1, answer.sdp)
        .await
        .expect("publisher remote answer");
    (Arc::new(viewer), connected_rx)
}

// A separate integration-test process starts without a default CryptoProvider.
// Completing ICE alone does not exercise the Rustls verifier used by DTLS.
#[tokio::test]
async fn publisher_initializes_crypto_provider_and_completes_dtls_handshake() {
    assert!(rustls::crypto::CryptoProvider::get_default().is_none());
    let publisher = WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    });
    let provider = rustls::crypto::CryptoProvider::get_default()
        .expect("publisher installs the process crypto provider")
        .clone();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(initialize_crypto_provider);
        }
    });
    assert!(Arc::ptr_eq(
        &provider,
        rustls::crypto::CryptoProvider::get_default().expect("provider remains installed")
    ));
    // Exercise the same implicit verifier builder called by the DTLS transport.
    let _verifier =
        rustls::client::WebPkiServerVerifier::builder(Arc::new(rustls::RootCertStore::empty()));
    let (viewer, mut connected_rx) = connect_viewer(&publisher).await;
    let connected = tokio::time::timeout(Duration::from_secs(10), connected_rx.recv()).await;
    // Release sockets and transport tasks even if the handshake times out.
    publisher.close_all().await;
    viewer.close().await.expect("close viewer");
    connected
        .expect("complete ICE and DTLS handshake without Rustls provider panic")
        .expect("connected event");
}
