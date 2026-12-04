//! `TeamSpeak` signaling adapter over the generic `StreamForge` media publisher.
use crate::config::env::Environment;
use crate::shared::error::{AppError, AppResult};
use std::collections::HashMap;
use streamforge_rs::{
    Error,
    webrtc::{Config, Publisher, Track},
};
use tokio::sync::Mutex;
use webrtc::ice_transport::ice_server::RTCIceServer;

pub const MAX_WEBRTC_VIEWERS: usize = 8;
pub const STREAM_ID: &str = "soundbot-screen";

#[derive(Debug, Clone)]
pub struct IceConfig {
    pub stun_url: String,
    pub turn_url: String,
    pub turn_username: String,
    pub turn_password: String,
}

impl IceConfig {
    pub fn from_env(env: &Environment) -> Self {
        Self {
            stun_url: env.webrtc_stun_url.clone(),
            turn_url: env.webrtc_turn_url.clone(),
            turn_username: env.webrtc_turn_username.clone(),
            turn_password: env.webrtc_turn_password.clone(),
        }
    }

    pub fn to_ice_servers(&self) -> Vec<RTCIceServer> {
        let mut servers = Vec::new();
        if !self.stun_url.is_empty() {
            servers.push(RTCIceServer {
                urls: vec![self.stun_url.clone()],
                ..Default::default()
            });
        }
        if !self.turn_url.is_empty() {
            servers.push(RTCIceServer {
                urls: vec![self.turn_url.clone()],
                username: self.turn_username.clone(),
                credential: self.turn_password.clone(),
            });
        }
        servers
    }
}

pub type IceCandidateSender =
    tokio::sync::mpsc::UnboundedSender<(u64, String, Option<String>, Option<u16>)>;

struct PendingIce {
    sender: IceCandidateSender,
    candidates: Vec<(String, Option<String>, Option<u16>)>,
}

pub struct WebRtcPublisher {
    inner: Result<Publisher, Error>,
    signaling: Mutex<()>,
    pending_ice: Mutex<HashMap<u64, PendingIce>>,
}
fn signaling_error(error: Error) -> AppError {
    match error {
        Error::Exhausted(_) => AppError::conflict("WebRTC resource limit exceeded"),
        other => crate::infrastructure::streamforge_media::media_error(other),
    }
}
impl WebRtcPublisher {
    pub fn new(ice: IceConfig) -> Self {
        crate::infrastructure::tls::initialize_crypto_provider();
        let IceConfig {
            stun_url,
            turn_url,
            turn_username,
            turn_password,
        } = ice;
        let mut ice_servers = Vec::new();
        if !stun_url.is_empty() {
            ice_servers.push(streamforge_rs::webrtc::IceServer {
                urls: vec![stun_url],
                ..Default::default()
            });
        }
        if !turn_url.is_empty() {
            ice_servers.push(streamforge_rs::webrtc::IceServer {
                urls: vec![turn_url],
                username: turn_username,
                credential: turn_password,
            });
        }
        Self {
            inner: Publisher::new(Config {
                viewers: MAX_WEBRTC_VIEWERS,
                stream_id: STREAM_ID.into(),
                audio_first: true,
                ice_servers,
                ..Config::default()
            }),
            signaling: Mutex::new(()),
            pending_ice: Mutex::new(HashMap::new()),
        }
    }
    fn publisher(&self) -> AppResult<&Publisher> {
        self.inner
            .as_ref()
            .map_err(|_| AppError::service_unavailable("Invalid WebRTC configuration"))
    }
    pub async fn viewer_count(&self) -> usize {
        match &self.inner {
            Ok(publisher) => publisher.viewers().await,
            Err(_) => 0,
        }
    }
    pub async fn create_offer_for_viewer(&self, viewer_id: u64) -> AppResult<String> {
        self.create_offer_for_viewer_with_ice(viewer_id, None).await
    }
    pub async fn create_offer_for_viewer_with_ice(
        &self,
        viewer_id: u64,
        ice_tx: Option<IceCandidateSender>,
    ) -> AppResult<String> {
        let _signaling = self.signaling.lock().await;
        let publisher = self.publisher()?;
        // Reconnect closes the old transport before admitting a replacement for the same viewer.
        self.pending_ice.lock().await.remove(&viewer_id);
        publisher.remove(viewer_id).await.map_err(signaling_error)?;
        let sdp = publisher.offer(viewer_id).await.map_err(signaling_error)?;
        // StreamForge returns a fully gathered offer. TeamSpeak owns serialization
        // and routing of candidate notifications; no signaling transport enters the library.
        if let Some(sender) = ice_tx {
            let mut index = None;
            let mut mid = None;
            let mut candidates = Vec::new();
            for line in sdp.lines() {
                if line.starts_with("m=") {
                    index = Some(index.map_or(0_u16, |value: u16| value.saturating_add(1)));
                    mid = None;
                } else if let Some(value) = line.strip_prefix("a=mid:") {
                    mid = Some(value.to_owned());
                } else if let Some(candidate) = line.strip_prefix("a=candidate:") {
                    candidates.push((format!("candidate:{candidate}"), mid.clone(), index));
                }
            }
            self.pending_ice
                .lock()
                .await
                .insert(viewer_id, PendingIce { sender, candidates });
        }
        Ok(sdp)
    }
    /// Send candidate notifications only after the caller has delivered the offer.
    pub async fn publish_ice_candidates(&self, viewer_id: u64) -> AppResult<()> {
        let pending = self.pending_ice.lock().await.remove(&viewer_id);
        if let Some(pending) = pending {
            for (candidate, mid, index) in pending.candidates {
                if pending
                    .sender
                    .send((viewer_id, candidate, mid, index))
                    .is_err()
                {
                    self.publisher()?
                        .remove(viewer_id)
                        .await
                        .map_err(signaling_error)?;
                    return Err(AppError::service_unavailable(
                        "TeamSpeak ICE signaling receiver closed",
                    ));
                }
            }
        }
        Ok(())
    }
    pub async fn add_ice_candidate(
        &self,
        viewer_id: u64,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> AppResult<()> {
        self.publisher()?
            .candidate(viewer_id, candidate, sdp_mid, sdp_mline_index)
            .await
            .map_err(signaling_error)
    }
    pub async fn set_remote_answer(&self, viewer_id: u64, answer_sdp: String) -> AppResult<()> {
        self.publisher()?
            .answer(viewer_id, answer_sdp)
            .await
            .map_err(signaling_error)
    }
    pub async fn write_video_rtp(&self, packet: &[u8]) -> AppResult<()> {
        self.publisher()?
            .send(Track::Video, packet)
            .await
            .map_err(signaling_error)?;
        Ok(())
    }
    pub async fn write_audio_rtp(&self, packet: &[u8]) -> AppResult<()> {
        self.publisher()?
            .send(Track::Audio, packet)
            .await
            .map_err(signaling_error)?;
        Ok(())
    }
    pub async fn remove_viewer(&self, viewer_id: u64) {
        self.pending_ice.lock().await.remove(&viewer_id);
        if let Ok(publisher) = &self.inner
            && let Err(error) = publisher.remove(viewer_id).await
        {
            tracing::error!(%error, "WebRTC viewer cleanup failed");
        }
    }
    pub async fn close_all(&self) {
        let _signaling = self.signaling.lock().await;
        self.pending_ice.lock().await.clear();
        if let Ok(publisher) = &self.inner
            && let Err(error) = publisher.disconnect_all().await
        {
            tracing::error!(%error, "WebRTC publisher cleanup failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn creates_vp8_and_opus_sdp_offer_and_enforces_viewer_limit() {
        let publisher = WebRtcPublisher::new(IceConfig {
            stun_url: "stun:stun.l.google.com:19302".to_owned(),
            turn_url: String::new(),
            turn_username: String::new(),
            turn_password: String::new(),
        });

        let sdp = publisher
            .create_offer_for_viewer(1)
            .await
            .expect("create offer");
        assert!(sdp.contains("m=video"));
        assert!(sdp.contains("VP8/90000"));
        assert!(sdp.contains("m=audio"));
        assert!(sdp.contains("opus/48000"));
        assert_eq!(publisher.viewer_count().await, 1);

        publisher.close_all().await;
        assert_eq!(publisher.viewer_count().await, 0);
    }
}
