//! Symptom: upgrading the shared backend retained a 21-KiB offer future in every
//! parent signaling task, triggering the existing large-future Clippy gate.
//! Expected: retain at most 8 KiB at the application boundary without disabling lint.
//! Reproduction: construct, but do not poll, an offer; no sockets are opened.
use soundbot_server::infrastructure::teamspeak::webrtc_publisher::{IceConfig, WebRtcPublisher};

#[test]
fn retains_bounded_offer_state_at_the_application_boundary() {
    let publisher = WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    });
    let future = publisher.create_offer_for_viewer(1);
    let retained = std::mem::size_of_val(&future);
    assert!(retained <= 8192, "offer retains {retained} bytes");
}
