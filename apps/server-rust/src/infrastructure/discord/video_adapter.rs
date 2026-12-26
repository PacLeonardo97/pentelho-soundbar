//! Discord video output adapter implementing [`VideoOutputAdapter`].
//!
//! Uses the exact same domain contract (`VideoOutputAdapter` / `VideoDistributor`) as
//! `Web` and `TeamSpeak`. Delivery to Discord viewers happens via the official Discord
//! Activity HTTP/WebM stream backed by the shared [`LiveWebmStream`] (zero duplicate
//! transcoding, zero duplicate Songbird audio).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use serde_json::json;
use tokio::sync::broadcast;

use crate::domain::history::MediaTarget;
use crate::domain::media::{VideoOutputAdapter, VideoSessionInfo};
use crate::infrastructure::media::webm_stream::LiveWebmSubscription;
use crate::interfaces::ws::WsEnvelope;

/// Platform-agnostic video output adapter for `MediaTarget::Discord`.
#[derive(Clone)]
pub struct DiscordVideoAdapter {
    ws_tx: broadcast::Sender<WsEnvelope>,
    active_session: Arc<RwLock<Option<VideoSessionInfo>>>,
}

impl DiscordVideoAdapter {
    #[must_use]
    pub fn new(ws_tx: broadcast::Sender<WsEnvelope>) -> Self {
        Self {
            ws_tx,
            active_session: Arc::new(RwLock::new(None)),
        }
    }

    /// Returns metadata for the currently active Discord video session, if any.
    #[must_use]
    pub fn active_session(&self) -> Option<VideoSessionInfo> {
        self.active_session
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Subscribes an authorized Discord Activity viewer to the live `WebM` stream
    /// produced by the shared video pipeline.
    #[must_use]
    pub fn subscribe_stream(&self) -> Option<(String, LiveWebmSubscription)> {
        let session = self.active_session()?;
        let subscription = session.media_stream.subscribe()?;
        Some((session.session_id, subscription))
    }

    /// Returns the number of currently connected Discord Activity stream viewers.
    #[must_use]
    pub fn viewer_count(&self) -> usize {
        self.active_session()
            .map_or(0, |session| session.media_stream.viewer_count())
    }
}

impl VideoOutputAdapter for DiscordVideoAdapter {
    fn name(&self) -> &'static str {
        "discord"
    }

    fn target(&self) -> MediaTarget {
        MediaTarget::Discord
    }

    fn on_session_started(&self, session: VideoSessionInfo) {
        let session_id = session.session_id.clone();
        let title = session.title.clone();
        *self
            .active_session
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session);
        tracing::info!(
            session_id = %session_id,
            title = %title,
            "Discord video output adapter attached to live session"
        );
        let _ = self.ws_tx.send(WsEnvelope::new(
            "video:published",
            json!({ "target": "discord", "sessionId": session_id }),
        ));
    }

    fn on_session_ended<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let ended = {
                let mut guard = self
                    .active_session
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard
                    .as_ref()
                    .is_some_and(|active| active.session_id == session_id)
                {
                    guard.take()
                } else {
                    None
                }
            };
            if let Some(session) = ended {
                session.media_stream.close();
                tracing::info!(
                    session_id = %session.session_id,
                    "Discord video output adapter detached from ended session"
                );
            }
        })
    }
}
