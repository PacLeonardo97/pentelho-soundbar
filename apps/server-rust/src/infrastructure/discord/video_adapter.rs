//! Discord video output adapter implementing [`VideoOutputAdapter`].
//!
//! Uses the exact same domain contract (`VideoOutputAdapter` / `VideoDistributor`) as
//! `Web` and `TeamSpeak`. Delivery to Discord viewers happens via the official Discord
//! Activity HTTP/`WebM` stream backed by the shared [`LiveWebmStream`] (zero duplicate
//! transcoding, zero duplicate Songbird audio).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use serde_json::json;
use tokio::sync::broadcast;

use crate::domain::history::MediaTarget;
use crate::domain::media::{VideoOutputAdapter, VideoSessionInfo};
use crate::infrastructure::discord::activity_auth::ActivitySessionStore;
use crate::infrastructure::media::webm_stream::LiveWebmSubscription;
use crate::interfaces::ws::WsEnvelope;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq)]
struct BoundActivityScope {
    guild: String,
    channel: String,
    instance: String,
}

/// Platform-agnostic video output adapter for `MediaTarget::Discord`.
#[derive(Clone)]
pub struct DiscordVideoAdapter {
    ws_tx: broadcast::Sender<WsEnvelope>,
    active_session: Arc<RwLock<Option<VideoSessionInfo>>>,
    bound_scope: Arc<RwLock<Option<BoundActivityScope>>>,
    sessions: ActivitySessionStore,
}

impl DiscordVideoAdapter {
    #[must_use]
    pub fn new(ws_tx: broadcast::Sender<WsEnvelope>) -> Self {
        Self {
            ws_tx,
            active_session: Arc::new(RwLock::new(None)),
            bound_scope: Arc::new(RwLock::new(None)),
            sessions: ActivitySessionStore::new(),
        }
    }

    /// Returns the revocable Discord Activity viewer session store.
    #[must_use]
    pub fn sessions(&self) -> &ActivitySessionStore {
        &self.sessions
    }

    /// Revokes all active Activity viewer sessions for a participant who left a voice channel.
    pub fn revoke_participant_sessions(&self, user_id: u64, guild_id: u64, channel_id: u64) {
        let removed = self.sessions.revoke_participant(
            &user_id.to_string(),
            &guild_id.to_string(),
            &channel_id.to_string(),
        );
        if removed > 0 {
            tracing::info!(
                user_id,
                guild_id,
                channel_id,
                removed,
                "revoked Discord Activity sessions after voice channel departure"
            );
        }
    }

    /// Binds the active broadcast to the first authorized `(guild_id, channel_id, instance_id)`
    /// and rejects cross-server, cross-channel, or cross-instance access for the active session.
    pub fn verify_or_bind_scope(
        &self,
        guild_id: &str,
        channel_id: &str,
        instance_id: &str,
    ) -> AppResult<()> {
        if self.active_session().is_none() {
            return Ok(());
        }
        let mut guard = self
            .bound_scope
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let candidate = BoundActivityScope {
            guild: guild_id.to_owned(),
            channel: channel_id.to_owned(),
            instance: instance_id.to_owned(),
        };
        if let Some(ref existing) = *guard {
            if *existing != candidate {
                return Err(AppError::forbidden(
                    "Transmissão vinculada a outro servidor, canal ou instância da Activity",
                ));
            }
        } else {
            *guard = Some(candidate);
        }
        drop(guard);
        Ok(())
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
            .bound_scope
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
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
                *self
                    .bound_scope
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                session.media_stream.close();
                tracing::info!(
                    session_id = %session.session_id,
                    "Discord video output adapter detached from ended session"
                );
            }
        })
    }
}
