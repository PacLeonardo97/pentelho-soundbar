//! Platform-agnostic `StreamForge` WebRTC media publisher (VP8 + Opus).
//!
//! Serves N independent consumers (`TeamSpeak`, `Browser`, `External`) from a single
//! RTP encoding pipeline with per-consumer ownership tracking and fault isolation:
//! disconnecting or detaching one consumer kind never disrupts any other consumer.

use std::collections::HashMap;
use std::sync::{
    RwLock,
    atomic::{AtomicU64, Ordering},
};

use streamforge_rs::{
    Error,
    webrtc::{Config, Publisher, Track},
};
use tokio::sync::Mutex;

use crate::config::env::Environment;
use crate::shared::error::{AppError, AppResult};

pub const MAX_WEBRTC_VIEWERS: usize = 8;
pub const STREAM_ID: &str = "soundbot-screen";

/// Identifies which output adapter owns a given WebRTC viewer slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConsumerKind {
    TeamSpeak,
    Browser,
    External,
}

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
    owners: RwLock<HashMap<u64, ConsumerKind>>,
    feedback_epoch: AtomicU64,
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
            owners: RwLock::new(HashMap::new()),
            feedback_epoch: AtomicU64::new(0),
        }
    }

    fn publisher(&self) -> AppResult<&Publisher> {
        self.inner
            .as_ref()
            .map_err(|_| AppError::service_unavailable("Invalid WebRTC configuration"))
    }

    /// Feedback is bounded by the library; the pipeline owns and drops its subscription.
    pub fn subscribe_feedback(
        &self,
    ) -> AppResult<tokio::sync::broadcast::Receiver<streamforge_rs::webrtc::feedback::FeedbackEvent>>
    {
        Ok(self.publisher()?.subscribe_feedback())
    }

    /// Membership changes invalidate queued observations, including reused viewer IDs.
    pub fn feedback_membership(&self) -> (u64, Vec<u64>) {
        let owners = self
            .owners
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            self.feedback_epoch.load(Ordering::SeqCst),
            owners.keys().copied().collect(),
        )
    }

    fn remove_feedback_owner(&self, viewer_id: u64) {
        let mut owners = self
            .owners
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        owners.remove(&viewer_id);
        self.feedback_epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub async fn viewer_count(&self) -> usize {
        match &self.inner {
            Ok(publisher) => publisher.viewers().await,
            Err(_) => 0,
        }
    }

    /// Returns the active viewer count owned by a specific output adapter (`ConsumerKind`).
    pub fn viewer_count_by(&self, kind: ConsumerKind) -> usize {
        self.owners
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .filter(|&&owner| owner == kind)
            .count()
    }

    pub async fn create_offer_for_viewer(&self, viewer_id: u64) -> AppResult<String> {
        self.create_offer_for_consumer(viewer_id, ConsumerKind::External, None)
            .await
    }

    pub async fn create_offer_for_viewer_with_ice(
        &self,
        viewer_id: u64,
        ice_tx: Option<IceCandidateSender>,
    ) -> AppResult<String> {
        self.create_offer_for_consumer(viewer_id, ConsumerKind::TeamSpeak, ice_tx)
            .await
    }

    /// Creates a gathered WebRTC SDP offer and associates the viewer slot with its `ConsumerKind`.
    pub async fn create_offer_for_consumer(
        &self,
        viewer_id: u64,
        kind: ConsumerKind,
        ice_tx: Option<IceCandidateSender>,
    ) -> AppResult<String> {
        let _signaling = self.signaling.lock().await;
        let publisher = self.publisher()?;
        // Reconnect closes the old transport before admitting a replacement for the same viewer.
        self.pending_ice.lock().await.remove(&viewer_id);
        self.remove_feedback_owner(viewer_id);
        publisher.remove(viewer_id).await.map_err(signaling_error)?;
        let sdp = Box::pin(publisher.offer(viewer_id))
            .await
            .map_err(signaling_error)?;
        {
            let mut owners = self
                .owners
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            owners.insert(viewer_id, kind);
            self.feedback_epoch.fetch_add(1, Ordering::SeqCst);
        }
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

    /// Sends buffered ICE candidate notifications after the caller has delivered the offer.
    pub async fn publish_ice_candidates(&self, viewer_id: u64) -> AppResult<()> {
        let pending = self.pending_ice.lock().await.remove(&viewer_id);
        if let Some(pending) = pending {
            for (candidate, mid, index) in pending.candidates {
                if pending
                    .sender
                    .send((viewer_id, candidate, mid, index))
                    .is_err()
                {
                    self.remove_feedback_owner(viewer_id);
                    self.publisher()?
                        .remove(viewer_id)
                        .await
                        .map_err(signaling_error)?;
                    return Err(AppError::service_unavailable(
                        "ICE signaling receiver closed",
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
        self.remove_feedback_owner(viewer_id);
        self.pending_ice.lock().await.remove(&viewer_id);
        if let Ok(publisher) = &self.inner
            && let Err(error) = publisher.remove(viewer_id).await
        {
            tracing::error!(%error, "WebRTC viewer cleanup failed");
        }
    }

    /// Removes only viewers belonging to `kind`, leaving all other consumer adapters untouched.
    pub async fn remove_all_for(&self, kind: ConsumerKind) -> usize {
        let ids: Vec<u64> = {
            let mut guard = self
                .owners
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let matching: Vec<u64> = guard
                .iter()
                .filter_map(|(&id, &owner)| (owner == kind).then_some(id))
                .collect();
            for id in &matching {
                guard.remove(id);
            }
            self.feedback_epoch.fetch_add(1, Ordering::SeqCst);
            matching
        };
        let removed = ids.len();
        for viewer_id in ids {
            self.pending_ice.lock().await.remove(&viewer_id);
            if let Ok(publisher) = &self.inner
                && let Err(error) = publisher.remove(viewer_id).await
            {
                tracing::warn!(%error, viewer_id, ?kind, "consumer viewer cleanup failed");
            }
        }
        removed
    }

    pub async fn close_all(&self) {
        let _signaling = self.signaling.lock().await;
        self.pending_ice.lock().await.clear();
        {
            let mut owners = self
                .owners
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            owners.clear();
            self.feedback_epoch.fetch_add(1, Ordering::SeqCst);
        }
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

    #[tokio::test]
    async fn removing_teamspeak_consumers_preserves_browser_consumers() {
        let publisher = WebRtcPublisher::new(IceConfig {
            stun_url: String::new(),
            turn_url: String::new(),
            turn_username: String::new(),
            turn_password: String::new(),
        });

        let ts_id = 42u64;
        let browser_id = (1u64 << 62) | 1;
        let _ = publisher
            .create_offer_for_consumer(ts_id, ConsumerKind::TeamSpeak, None)
            .await
            .expect("ts offer");
        let _ = publisher
            .create_offer_for_consumer(browser_id, ConsumerKind::Browser, None)
            .await
            .expect("browser offer");

        assert_eq!(publisher.viewer_count().await, 2);
        assert_eq!(publisher.viewer_count_by(ConsumerKind::TeamSpeak), 1);
        assert_eq!(publisher.viewer_count_by(ConsumerKind::Browser), 1);

        let removed = publisher.remove_all_for(ConsumerKind::TeamSpeak).await;
        assert_eq!(removed, 1);
        assert_eq!(publisher.viewer_count_by(ConsumerKind::TeamSpeak), 0);
        assert_eq!(publisher.viewer_count_by(ConsumerKind::Browser), 1);
        assert_eq!(publisher.viewer_count().await, 1);

        publisher.close_all().await;
        assert_eq!(publisher.viewer_count().await, 0);
    }
}
