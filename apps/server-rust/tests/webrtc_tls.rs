use std::sync::Arc;
use std::time::Duration;

use soundbot_server::infrastructure::teamspeak::webrtc_publisher::{IceConfig, WebRtcPublisher};
use soundbot_server::infrastructure::tls::initialize_crypto_provider;
use webrtc::api::APIBuilder;
use webrtc::api::media_engine::MediaEngine;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;

async fn connect_viewer(publisher: &WebRtcPublisher) -> Arc<RTCPeerConnection> {
    let mut media_engine = MediaEngine::default();
    media_engine.register_default_codecs().expect("codecs");
    let api = APIBuilder::new().with_media_engine(media_engine).build();
    let viewer = Arc::new(
        api.new_peer_connection(RTCConfiguration::default())
            .await
            .expect("viewer peer"),
    );
    let offer = publisher.create_offer_for_viewer(1).await.expect("offer");
    viewer
        .set_remote_description(RTCSessionDescription::offer(offer).expect("parse offer"))
        .await
        .expect("remote offer");
    let mut gathered = viewer.gathering_complete_promise().await;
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
    viewer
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
    let viewer = connect_viewer(&publisher).await;
    let connected = tokio::time::timeout(Duration::from_secs(10), async {
        while viewer.connection_state() != RTCPeerConnectionState::Connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Release sockets and transport tasks even if the handshake times out.
    publisher.close_all().await;
    viewer.close().await.expect("close viewer");
    connected.expect("complete ICE and DTLS handshake without Rustls provider panic");
}
