//! `TeamSpeak` 6 screen-share video output adapter implementing [`VideoOutputAdapter`].
//!
//! Encapsulates all `TeamSpeak` 6 signaling (`setupstream`, `notifystreamstarted`,
//! `notifyjoinstreamrequest`, `notifystreamsignaling`, `notifystreamclientleft`,
//! `notifystreamstopped`, `stopstream`) with monotonic generation guards and task
//! cancellation so rapid session switches, timeouts, disconnects, or obsolete
//! notifications never race or terminate the global video session.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::json;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::app::AppState;
use crate::config::constants::VIDEO_DEFAULT_BITRATE_KBPS;
use crate::domain::media::{VideoOutputAdapter, VideoSessionInfo};
use crate::infrastructure::media::webrtc_publisher::{
    ConsumerKind, IceCandidateSender, WebRtcPublisher,
};
use crate::infrastructure::teamspeak::client::TeamSpeakManager;
use crate::infrastructure::teamspeak::stream_signaling::{
    ParsedSignal, StreamNotification, build_respond_join_stream_cmd, build_setup_stream_cmd,
    build_stop_stream_cmd, build_stream_signaling_cmd, encode_ice_candidate_signal,
    parse_signaling_json,
};
use crate::interfaces::ws::WsEnvelope;

type IceCandidateEvent = (u64, String, Option<String>, Option<u16>);

struct TeamSpeakVideoBinding {
    generation: u64,
    session_id: String,
    stream_id: String,
    publisher: Arc<WebRtcPublisher>,
    ice_tx: IceCandidateSender,
}

struct PendingStart {
    generation: u64,
    tx: oneshot::Sender<String>,
}

#[derive(Clone)]
pub struct TeamSpeakVideoAdapter {
    teamspeak: TeamSpeakManager,
    ws_tx: broadcast::Sender<WsEnvelope>,
    generation: Arc<AtomicU64>,
    active_session_id: Arc<RwLock<Option<String>>>,
    binding: Arc<Mutex<Option<TeamSpeakVideoBinding>>>,
    pending_start: Arc<Mutex<Option<PendingStart>>>,
    setup_abort: Arc<Mutex<Option<AbortHandle>>>,
}

impl TeamSpeakVideoAdapter {
    #[must_use]
    pub fn new(teamspeak: TeamSpeakManager, ws_tx: broadcast::Sender<WsEnvelope>) -> Self {
        Self {
            teamspeak,
            ws_tx,
            generation: Arc::new(AtomicU64::new(0)),
            active_session_id: Arc::new(RwLock::new(None)),
            binding: Arc::new(Mutex::new(None)),
            pending_start: Arc::new(Mutex::new(None)),
            setup_abort: Arc::new(Mutex::new(None)),
        }
    }

    /// Cleans up `TeamSpeak`-only video state when `TeamSpeak` disconnects mid-session,
    /// leaving the global video session and browser/app viewers completely untouched.
    pub async fn on_teamspeak_disconnected(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(handle) = self.setup_abort.lock().await.take() {
            handle.abort();
        }
        *self.pending_start.lock().await = None;
        if let Some(binding) = self.binding.lock().await.take() {
            let removed = binding
                .publisher
                .remove_all_for(ConsumerKind::TeamSpeak)
                .await;
            tracing::info!(
                session_id = %binding.session_id,
                removed_ts_viewers = removed,
                "TeamSpeak disconnected mid-video; detached only TeamSpeak viewers"
            );
        }
    }

    async fn setup_teamspeak_stream(&self, my_gen: u64, session: VideoSessionInfo) {
        // Detach any previous TS binding before requesting a new stream.
        if let Some(old) = self.binding.lock().await.take() {
            let _ = old.publisher.remove_all_for(ConsumerKind::TeamSpeak).await;
            if self.teamspeak.status().connected
                && let Ok(cmd) = build_stop_stream_cmd(&old.stream_id)
            {
                let _ = self.teamspeak.exec_raw_command(cmd).await;
            }
        }

        if self.generation.load(Ordering::SeqCst) != my_gen || !self.teamspeak.status().connected {
            return;
        }

        let (tx, rx) = oneshot::channel::<String>();
        *self.pending_start.lock().await = Some(PendingStart {
            generation: my_gen,
            tx,
        });

        let bitrate_bps = VIDEO_DEFAULT_BITRATE_KBPS.saturating_mul(1000);
        let setup_cmd = match build_setup_stream_cmd(&session.title, bitrate_bps, true) {
            Ok(cmd) => cmd,
            Err(error) => {
                self.clear_pending_if_gen(my_gen).await;
                tracing::warn!(%error, "failed to build TeamSpeak setupstream command; other consumers remain active");
                return;
            }
        };
        if let Err(error) = self.teamspeak.exec_raw_command(setup_cmd).await {
            self.clear_pending_if_gen(my_gen).await;
            tracing::warn!(%error, "TeamSpeak setupstream command failed; other consumers remain active");
            return;
        }

        let Ok(Ok(stream_id)) = tokio::time::timeout(Duration::from_secs(8), rx).await else {
            self.clear_pending_if_gen(my_gen).await;
            tracing::warn!(
                session_id = %session.session_id,
                "TeamSpeak 6 did not confirm setupstream within 8s; global video session stays active"
            );
            return;
        };

        // Guard against rapid session switch or detach while awaiting `notifystreamstarted`.
        if self.generation.load(Ordering::SeqCst) != my_gen {
            tracing::debug!(
                %stream_id,
                session_id = %session.session_id,
                "discarding stale TeamSpeak stream_id for superseded video session"
            );
            if self.teamspeak.status().connected
                && let Ok(cmd) = build_stop_stream_cmd(&stream_id)
            {
                let _ = self.teamspeak.exec_raw_command(cmd).await;
            }
            return;
        }

        let (ice_tx, mut ice_rx) = mpsc::unbounded_channel::<IceCandidateEvent>();
        let teamspeak_client = self.teamspeak.clone();
        let ice_stream_id = stream_id.clone();
        let ice_gen_ref = Arc::clone(&self.generation);
        tokio::spawn(async move {
            while let Some((viewer_id, candidate, sdp_mid, sdp_mline_index)) = ice_rx.recv().await {
                if ice_gen_ref.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let payload =
                    encode_ice_candidate_signal(&candidate, sdp_mid.as_deref(), sdp_mline_index);
                if let Ok(cmd) = build_stream_signaling_cmd(&ice_stream_id, viewer_id, &payload)
                    && let Err(err) = teamspeak_client.exec_raw_command(cmd).await
                {
                    tracing::warn!(error = %err, viewer_id, "failed to send ICE candidate via TS6");
                }
            }
        });

        *self.binding.lock().await = Some(TeamSpeakVideoBinding {
            generation: my_gen,
            session_id: session.session_id,
            stream_id: stream_id.clone(),
            publisher: session.publisher,
            ice_tx,
        });
        let _ = self.ws_tx.send(WsEnvelope::new(
            "video:published",
            json!({ "streamId": stream_id }),
        ));
    }

    async fn clear_pending_if_gen(&self, my_gen: u64) {
        let mut guard = self.pending_start.lock().await;
        if guard.as_ref().is_some_and(|p| p.generation == my_gen) {
            *guard = None;
        }
    }

    /// Handles incoming `TeamSpeak` 6 stream notifications with generation/session guards,
    /// discarding obsolete notifications and never stopping the global video session.
    #[allow(clippy::too_many_lines)]
    pub async fn handle_notification(&self, state: &AppState, notif: StreamNotification) {
        let current_gen = self.generation.load(Ordering::SeqCst);
        let current_session = self
            .active_session_id
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        match notif {
            StreamNotification::StreamStarted {
                stream_id,
                owner_client_id,
                ..
            } => {
                let own_clid = u64::from(self.teamspeak.client_id());
                if own_clid == 0 || owner_client_id == own_clid || owner_client_id == 0 {
                    let pending = {
                        let mut guard = self.pending_start.lock().await;
                        if guard.as_ref().is_some_and(|p| p.generation == current_gen) {
                            guard.take()
                        } else {
                            None
                        }
                    };
                    if let Some(pending) = pending {
                        let _ = pending.tx.send(stream_id);
                    }
                }
            }
            StreamNotification::JoinStreamRequest {
                stream_id,
                viewer_client_id,
                is_remove,
                ..
            } => {
                let active = {
                    let guard = self.binding.lock().await;
                    guard.as_ref().and_then(|b| {
                        let matches = b.stream_id == stream_id
                            && b.generation == current_gen
                            && current_session.as_deref() == Some(b.session_id.as_str());
                        matches.then(|| (Arc::clone(&b.publisher), b.ice_tx.clone()))
                    })
                };
                let Some((publisher, ice_tx)) = active else {
                    return;
                };
                if is_remove {
                    tracing::info!(viewer_client_id, %stream_id, "TS6 viewer withdrew stream join");
                    publisher.remove_viewer(viewer_client_id).await;
                } else {
                    tracing::info!(viewer_client_id, %stream_id, "TS6 viewer requested to watch stream");
                    match publisher
                        .create_offer_for_consumer(
                            viewer_client_id,
                            ConsumerKind::TeamSpeak,
                            Some(ice_tx),
                        )
                        .await
                    {
                        Ok(offer_sdp) => {
                            match build_respond_join_stream_cmd(
                                &stream_id,
                                viewer_client_id,
                                &offer_sdp,
                                true,
                            ) {
                                Ok(cmd) => match self.teamspeak.exec_raw_command(cmd).await {
                                    Ok(()) => {
                                        if let Err(error) =
                                            publisher.publish_ice_candidates(viewer_client_id).await
                                        {
                                            tracing::warn!(%error, viewer_client_id, "failed to send gathered ICE candidates after offer");
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!(error = %err, viewer_client_id, "failed to send respondjoinstreamrequest");
                                    }
                                },
                                Err(err) => {
                                    tracing::warn!(error = %err, viewer_client_id, "respondjoinstreamrequest exceeded TS6 line limit");
                                }
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, viewer_client_id, "failed to create WebRTC offer for TS6 viewer");
                            if let Ok(cmd) = build_respond_join_stream_cmd(
                                &stream_id,
                                viewer_client_id,
                                "",
                                false,
                            ) {
                                let _ = self.teamspeak.exec_raw_command(cmd).await;
                            }
                        }
                    }
                }
                state
                    .video_player
                    .sync_viewer_counts(state, &publisher)
                    .await;
            }
            StreamNotification::StreamSignaling {
                stream_id,
                from_client_id,
                json: raw_json,
            } => {
                let publisher = {
                    let guard = self.binding.lock().await;
                    guard.as_ref().and_then(|b| {
                        (b.stream_id == stream_id && b.generation == current_gen)
                            .then(|| Arc::clone(&b.publisher))
                    })
                };
                let Some(publisher) = publisher else {
                    return;
                };
                match parse_signaling_json(&raw_json) {
                    ParsedSignal::Answer(sdp) => {
                        if let Err(err) = publisher.set_remote_answer(from_client_id, sdp).await {
                            tracing::warn!(error = %err, from_client_id, "failed to apply TS6 viewer SDP answer");
                        }
                    }
                    ParsedSignal::IceCandidate {
                        candidate,
                        sdp_mid,
                        sdp_mline_index,
                    } => {
                        if let Err(err) = publisher
                            .add_ice_candidate(from_client_id, candidate, sdp_mid, sdp_mline_index)
                            .await
                        {
                            tracing::debug!(error = %err, from_client_id, "failed to add TS6 viewer ICE candidate");
                        }
                    }
                    ParsedSignal::Unknown => {}
                }
            }
            StreamNotification::StreamClientLeft {
                stream_id,
                viewer_client_id,
            } => {
                let publisher = {
                    let guard = self.binding.lock().await;
                    guard.as_ref().and_then(|b| {
                        (b.stream_id == stream_id && b.generation == current_gen)
                            .then(|| Arc::clone(&b.publisher))
                    })
                };
                if let Some(publisher) = publisher {
                    publisher.remove_viewer(viewer_client_id).await;
                    state
                        .video_player
                        .sync_viewer_counts(state, &publisher)
                        .await;
                }
            }
            StreamNotification::StreamStopped { stream_id, .. } => {
                // TeamSpeak stopping its own stream detaches ONLY TeamSpeak viewers.
                let detached = {
                    let mut guard = self.binding.lock().await;
                    if guard
                        .as_ref()
                        .is_some_and(|b| b.stream_id == stream_id && b.generation == current_gen)
                    {
                        guard.take()
                    } else {
                        None
                    }
                };
                if let Some(binding) = detached {
                    let removed = binding
                        .publisher
                        .remove_all_for(ConsumerKind::TeamSpeak)
                        .await;
                    tracing::info!(
                        %stream_id,
                        removed_ts_viewers = removed,
                        remaining_browser_viewers = binding.publisher.viewer_count_by(ConsumerKind::Browser),
                        "TeamSpeak stream stopped; detached only TeamSpeak consumers and preserved global video session"
                    );
                    state
                        .video_player
                        .sync_viewer_counts(state, &binding.publisher)
                        .await;
                }
            }
            StreamNotification::StreamInfo { .. } => {}
        }
    }
}

impl VideoOutputAdapter for TeamSpeakVideoAdapter {
    fn name(&self) -> &'static str {
        "teamspeak"
    }

    fn target(&self) -> crate::domain::history::MediaTarget {
        crate::domain::history::MediaTarget::TeamSpeak
    }

    fn on_session_started(&self, session: VideoSessionInfo) {
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *self
            .active_session_id
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session.session_id.clone());

        if !self.teamspeak.status().connected {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let adapter = self.clone();
        let abort_slot = Arc::clone(&self.setup_abort);
        let task = handle.spawn(async move {
            adapter.setup_teamspeak_stream(my_gen, session).await;
        });
        let new_abort = task.abort_handle();
        handle.spawn(async move {
            let mut guard = abort_slot.lock().await;
            if let Some(prev) = guard.replace(new_abort) {
                prev.abort();
            }
        });
    }

    fn on_session_ended<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let is_active = {
                let mut guard = self
                    .active_session_id
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.as_deref() == Some(session_id) {
                    *guard = None;
                    true
                } else {
                    false
                }
            };
            if is_active {
                self.generation.fetch_add(1, Ordering::SeqCst);
                if let Some(handle) = self.setup_abort.lock().await.take() {
                    handle.abort();
                }
                *self.pending_start.lock().await = None;
            }
            let binding = {
                let mut guard = self.binding.lock().await;
                if guard.as_ref().is_some_and(|b| b.session_id == session_id) {
                    guard.take()
                } else {
                    None
                }
            };
            if let Some(binding) = binding {
                let _ = binding
                    .publisher
                    .remove_all_for(ConsumerKind::TeamSpeak)
                    .await;
                if self.teamspeak.status().connected
                    && let Ok(cmd) = build_stop_stream_cmd(&binding.stream_id)
                {
                    let _ = self.teamspeak.exec_raw_command(cmd).await;
                }
            }
        })
    }
}
