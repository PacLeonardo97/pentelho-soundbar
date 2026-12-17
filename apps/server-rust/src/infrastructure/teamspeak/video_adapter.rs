//! `TeamSpeak` 6 screen-share video output adapter.
//!
//! Encapsulates all `TeamSpeak` 6 signaling (`setupstream`, `notifystreamstarted`,
//! `notifyjoinstreamrequest`, `notifystreamsignaling`, `notifystreamclientleft`,
//! `notifystreamstopped`, `stopstream`) so the core video session remains 100%
//! platform-agnostic. Failure, timeout, disconnection, or `StreamStopped` from
//! `TeamSpeak` detaches **only** `TeamSpeak` viewers and never stops the global
//! media session or disconnects browser/app consumers.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::app::AppState;
use crate::config::constants::VIDEO_DEFAULT_BITRATE_KBPS;
use crate::infrastructure::media::webrtc_publisher::{
    ConsumerKind, IceCandidateSender, WebRtcPublisher,
};
use crate::infrastructure::teamspeak::stream_signaling::{
    ParsedSignal, StreamNotification, build_respond_join_stream_cmd, build_setup_stream_cmd,
    build_stop_stream_cmd, build_stream_signaling_cmd, encode_ice_candidate_signal,
    parse_signaling_json,
};

type IceCandidateEvent = (u64, String, Option<String>, Option<u16>);

struct TeamSpeakVideoBinding {
    stream_id: String,
    publisher: Arc<WebRtcPublisher>,
    ice_tx: IceCandidateSender,
}

#[derive(Clone, Default)]
pub struct TeamSpeakVideoAdapter {
    binding: Arc<Mutex<Option<TeamSpeakVideoBinding>>>,
    started_tx: Arc<Mutex<Option<oneshot::Sender<String>>>>,
}

impl TeamSpeakVideoAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches the `TeamSpeak` 6 output adapter to an already-running platform-agnostic
    /// video session in a non-blocking, fault-isolated manner.
    pub fn attach_session(&self, state: &AppState, title: String, publisher: Arc<WebRtcPublisher>) {
        if !state.teamspeak.status().connected {
            return;
        }
        let adapter = self.clone();
        let state_bg = state.clone();
        tokio::spawn(async move {
            adapter
                .setup_teamspeak_stream(&state_bg, &title, publisher)
                .await;
        });
    }

    async fn setup_teamspeak_stream(
        &self,
        state: &AppState,
        title: &str,
        publisher: Arc<WebRtcPublisher>,
    ) {
        let (tx, rx) = oneshot::channel::<String>();
        *self.started_tx.lock().await = Some(tx);

        let bitrate_bps = VIDEO_DEFAULT_BITRATE_KBPS.saturating_mul(1000);
        let setup_cmd = match build_setup_stream_cmd(title, bitrate_bps, true) {
            Ok(cmd) => cmd,
            Err(error) => {
                *self.started_tx.lock().await = None;
                tracing::warn!(%error, "failed to build TeamSpeak setupstream command; browser viewers remain active");
                return;
            }
        };
        if let Err(error) = state.teamspeak.exec_raw_command(setup_cmd).await {
            *self.started_tx.lock().await = None;
            tracing::warn!(%error, "TeamSpeak setupstream command failed; browser viewers remain active");
            return;
        }

        let Ok(Ok(stream_id)) = tokio::time::timeout(Duration::from_secs(8), rx).await else {
            *self.started_tx.lock().await = None;
            tracing::warn!(
                "TeamSpeak 6 did not confirm setupstream within 8s; keeping global video session alive for other consumers"
            );
            return;
        };

        let (ice_tx, mut ice_rx) = mpsc::unbounded_channel::<IceCandidateEvent>();
        let ice_state = state.clone();
        let ice_stream_id = stream_id.clone();
        tokio::spawn(async move {
            while let Some((viewer_id, candidate, sdp_mid, sdp_mline_index)) = ice_rx.recv().await {
                let payload =
                    encode_ice_candidate_signal(&candidate, sdp_mid.as_deref(), sdp_mline_index);
                if let Ok(cmd) = build_stream_signaling_cmd(&ice_stream_id, viewer_id, &payload)
                    && let Err(err) = ice_state.teamspeak.exec_raw_command(cmd).await
                {
                    tracing::warn!(error = %err, viewer_id, "failed to send ICE candidate via TS6");
                }
            }
        });

        *self.binding.lock().await = Some(TeamSpeakVideoBinding {
            stream_id: stream_id.clone(),
            publisher,
            ice_tx,
        });
        state.broadcast("video:published", json!({ "streamId": stream_id }));
    }

    /// Detaches the `TeamSpeak` adapter when the global video session stops or finishes.
    pub async fn detach_session(&self, state: &AppState) {
        *self.started_tx.lock().await = None;
        let binding = self.binding.lock().await.take();
        if let Some(binding) = binding {
            let _ = binding
                .publisher
                .remove_all_for(ConsumerKind::TeamSpeak)
                .await;
            if state.teamspeak.status().connected
                && let Ok(cmd) = build_stop_stream_cmd(&binding.stream_id)
            {
                let _ = state.teamspeak.exec_raw_command(cmd).await;
            }
        }
    }

    /// Handles incoming `TeamSpeak` 6 stream notifications without ever terminating the
    /// global video session or interrupting non-`TeamSpeak` consumers.
    #[allow(clippy::too_many_lines)]
    pub async fn handle_notification(&self, state: &AppState, notif: StreamNotification) {
        match notif {
            StreamNotification::StreamStarted {
                stream_id,
                owner_client_id,
                ..
            } => {
                let own_clid = u64::from(state.teamspeak.client_id());
                if (own_clid == 0 || owner_client_id == own_clid || owner_client_id == 0)
                    && let Some(tx) = self.started_tx.lock().await.take()
                {
                    let _ = tx.send(stream_id);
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
                        (b.stream_id == stream_id)
                            .then(|| (Arc::clone(&b.publisher), b.ice_tx.clone()))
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
                                Ok(cmd) => match state.teamspeak.exec_raw_command(cmd).await {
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
                                let _ = state.teamspeak.exec_raw_command(cmd).await;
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
                    guard
                        .as_ref()
                        .and_then(|b| (b.stream_id == stream_id).then(|| Arc::clone(&b.publisher)))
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
                    guard
                        .as_ref()
                        .and_then(|b| (b.stream_id == stream_id).then(|| Arc::clone(&b.publisher)))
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
                // CRITICAL: TeamSpeak ending its own stream (e.g. zero TS6 viewers or channel
                // change) must detach ONLY TeamSpeak viewers and NEVER terminate the global
                // video session or interrupt browser/app consumers.
                let detached = {
                    let mut guard = self.binding.lock().await;
                    if guard.as_ref().is_some_and(|b| b.stream_id == stream_id) {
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
