//! Explicit process-wide TLS provider selection shared by HTTP and WebRTC/DTLS.

/// Select ring before any implicit Rustls verifier/configuration builder runs.
///
/// Torrent HTTP and WebRTC enable different Rustls providers through Cargo's
/// additive features. Automatic provider selection is therefore ambiguous.
/// Preserve a provider already installed by an embedding application; concurrent
/// callers may lose the installation race and safely use the winner.
pub fn initialize_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}
