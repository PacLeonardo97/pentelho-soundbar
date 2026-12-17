use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{Mutex, mpsc, oneshot};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::config::constants::{
    VIDEO_DEFAULT_BITRATE_KBPS, VIDEO_DEFAULT_FPS, VIDEO_DEFAULT_HEIGHT, VIDEO_DEFAULT_WIDTH,
};
use crate::domain::audio::playback::RepeatMode;
use crate::domain::prefetch::{PrefetchedVideoMedia, video_prefetch_key};
use crate::domain::torrent::engine::{TorrentHttpStream, TorrentPlaybackMetrics};
use crate::infrastructure::music_provider::normalize_youtube_video_url;
use crate::infrastructure::repositories::queue::MediaQueueRepository;
use crate::infrastructure::repositories::video::{VideoItem, VideoRepository};
use crate::infrastructure::teamspeak::stream_signaling::{
    ParsedSignal, StreamNotification, build_respond_join_stream_cmd, build_setup_stream_cmd,
    build_stop_stream_cmd, build_stream_signaling_cmd, encode_ice_candidate_signal,
    parse_signaling_json,
};
use crate::infrastructure::teamspeak::webrtc_publisher::{IceConfig, WebRtcPublisher};
use crate::shared::error::{AppError, AppResult};
use crate::shared::security::assert_scoped_path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VideoPlayerState {
    Idle,
    Connecting,
    Buffering,
    Playing,
    Paused,
    Stopped,
    Error,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VideoPlaybackStatus {
    pub state: VideoPlayerState,
    pub available: bool,
    pub current_video: Option<VideoItem>,
    pub position: f64,
    pub duration: Option<f64>,
    pub volume: u8,
    pub viewers: usize,
    pub resolution: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub seekable: bool,
    pub repeat: RepeatMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torrent: Option<TorrentPlaybackMetrics>,
}

type IceCandidateEvent = (u64, String, Option<String>, Option<u16>);

struct ActiveBroadcast {
    stream_id: Option<String>,
    publisher: Arc<WebRtcPublisher>,
    ice_tx: mpsc::UnboundedSender<IceCandidateEvent>,
    stop_flag: Arc<AtomicBool>,
    history_id: String,
    controls: super::pipeline::PipelineHandle,
}

#[derive(Clone)]
pub struct VideoPlayerService {
    inner: Arc<RwLock<VideoPlaybackStatus>>,
    session: Arc<Mutex<Option<ActiveBroadcast>>>,
    started_tx: Arc<Mutex<Option<oneshot::Sender<String>>>>,
}

impl VideoPlayerService {
    pub fn new(available: bool, volume: u8) -> Self {
        Self {
            inner: Arc::new(RwLock::new(VideoPlaybackStatus {
                state: VideoPlayerState::Idle,
                available,
                current_video: None,
                position: 0.0,
                duration: None,
                volume: volume.min(100),
                viewers: 0,
                resolution: format!("{VIDEO_DEFAULT_WIDTH}x{VIDEO_DEFAULT_HEIGHT}"),
                fps: VIDEO_DEFAULT_FPS,
                bitrate_kbps: VIDEO_DEFAULT_BITRATE_KBPS,
                seekable: false,
                repeat: RepeatMode::Off,
                torrent: None,
            })),
            session: Arc::new(Mutex::new(None)),
            started_tx: Arc::new(Mutex::new(None)),
        }
    }

    pub fn status(&self) -> VideoPlaybackStatus {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn start(&self, video: VideoItem) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.duration = if video.duration > 0.0 {
            Some(video.duration)
        } else {
            None
        };
        guard.seekable = video.duration > 0.0;
        guard.current_video = Some(video);
        guard.position = 0.0;
        guard.state = VideoPlayerState::Playing;
        guard.clone()
    }

    /// Resolves the media source, publishes a `TeamSpeak` 6 screen-share stream (`setupstream`),
    /// attaches a WebRTC VP8+Opus publisher, and starts `ffmpeg` RTP streaming.
    #[allow(clippy::too_many_lines)]
    pub async fn start_broadcast(
        &self,
        state: &AppState,
        mut video: VideoItem,
    ) -> AppResult<VideoPlaybackStatus> {
        if !state.settings.application().video_enabled {
            return Err(AppError::service_unavailable(
                "Transmissão de vídeo desativada nas configurações",
            ));
        }

        // Stop any existing broadcast cleanly before starting a new one.
        let _ = self.stop_broadcast(state).await;

        let ts_connected = state.teamspeak.status().connected;
        let browser_only_video =
            !ts_connected && state.env.node_env != crate::config::env::NodeEnv::Test;

        // Immediately enter Connecting state for torrents so the UI displays live swarm status
        // while metadata/peers are being resolved.
        if video.provider == "torrent" && (ts_connected || browser_only_video) {
            let initial_metrics = TorrentPlaybackMetrics {
                swarm: "resolving_metadata".to_owned(),
                ..Default::default()
            };
            {
                let mut guard = self
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.current_video = Some(video.clone());
                guard.duration = if video.duration > 0.0 {
                    Some(video.duration)
                } else {
                    None
                };
                guard.seekable = video.duration > 0.0;
                guard.position = 0.0;
                guard.viewers = 0;
                guard.state = VideoPlayerState::Connecting;
                guard.torrent = Some(initial_metrics.clone());
            }
            broadcast_video_state(state, &self.status());
            broadcast_torrent_metrics(state, &video.id, &initial_metrics);
            let np_connecting = state.now_playing.start_video_session(
                crate::domain::now_playing::VideoSessionMeta {
                    title: video.title.clone(),
                    source: video.provider.clone(),
                    requested_by: None,
                    duration_ms: secs_to_ms_opt(video.duration),
                    state: crate::domain::now_playing::NowPlayingState::Connecting,
                    transport_ready: false,
                },
            );
            state.broadcast("now_playing.started", json!(np_connecting));
        }

        let media_source = match resolve_broadcast_media(state, &video).await {
            Ok(source) => source,
            Err(error) => {
                let err_msg = error.to_string();
                let np_end = state.now_playing.end_video_session(Some(err_msg.clone()));
                state.broadcast(
                    "now_playing.error",
                    json!({ "error": err_msg, "snapshot": np_end }),
                );
                state.broadcast("now_playing.ended", json!(np_end));
                return Err(error);
            }
        };
        let live_torrent_metrics = match &media_source {
            BroadcastMediaSource::TorrentStream(stream) => Some(stream.metrics()),
            _ => None,
        };
        if let Some(ref metrics) = live_torrent_metrics {
            self.update_torrent_metrics(Some(metrics.clone()));
            broadcast_torrent_metrics(state, &video.id, metrics);
        }
        // Torrent metadata initially has no duration. Probe only the application's
        // own Range endpoint, never a URL supplied directly by the caller.
        if video.duration <= 0.0
            && (ts_connected || browser_only_video)
            && let BroadcastMediaSource::TorrentStream(stream) = &media_source
        {
            match stream.probe().await {
                Ok(info) => {
                    video.duration = info.duration_secs;
                }
                Err(error) => {
                    tracing::warn!(%error,"Torrent media duration unavailable; seek remains disabled");
                }
            }
        }
        let history_id = record_video_history_start(state, &video);

        // In automated HTTP tests without TeamSpeak, update state cleanly without spawning FFmpeg.
        if !ts_connected && !browser_only_video {
            let status = self.start(video.clone());
            broadcast_video_state(state, &status);
            state.broadcast("video:started", json!(video));
            return Ok(status);
        }

        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.current_video = Some(video.clone());
            guard.duration = if video.duration > 0.0 {
                Some(video.duration)
            } else {
                None
            };
            guard.seekable = video.duration > 0.0;
            guard.position = 0.0;
            guard.viewers = 0;
            guard.state = VideoPlayerState::Connecting;
            guard.torrent = live_torrent_metrics;
        }
        broadcast_video_state(state, &self.status());
        if video.provider != "torrent" {
            let np_connecting = state.now_playing.start_video_session(
                crate::domain::now_playing::VideoSessionMeta {
                    title: video.title.clone(),
                    source: video.provider.clone(),
                    requested_by: None,
                    duration_ms: secs_to_ms_opt(video.duration),
                    state: crate::domain::now_playing::NowPlayingState::Connecting,
                    transport_ready: false,
                },
            );
            state.broadcast("now_playing.started", json!(np_connecting));
        }

        let stream_id = if ts_connected {
            let (tx, rx) = oneshot::channel::<String>();
            *self.started_tx.lock().await = Some(tx);

            let bitrate_bps = VIDEO_DEFAULT_BITRATE_KBPS.saturating_mul(1000);
            let setup_cmd = build_setup_stream_cmd(&video.title, bitrate_bps, true)?;
            state.teamspeak.exec_raw_command(setup_cmd).await?;

            let Ok(Ok(stream_id)) = tokio::time::timeout(Duration::from_secs(8), rx).await else {
                *self.started_tx.lock().await = None;
                finish_video_history(
                    state,
                    &history_id,
                    "error",
                    Some("Timeout aguardando notifystreamstarted do TeamSpeak 6"),
                );
                let mut guard = self
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.state = VideoPlayerState::Error;
                drop(guard);
                broadcast_video_state(state, &self.status());
                let err_msg = "Servidor TeamSpeak 6 não confirmou setupstream (verifique se o servidor suporta STREAM_P2P)";
                let np_end = state
                    .now_playing
                    .end_video_session(Some(err_msg.to_owned()));
                state.broadcast(
                    "now_playing.error",
                    json!({ "error": err_msg, "snapshot": np_end }),
                );
                state.broadcast("now_playing.ended", json!(np_end));
                return Err(AppError::service_unavailable(err_msg));
            };
            Some(stream_id)
        } else {
            None
        };

        let publisher = Arc::new(WebRtcPublisher::new(IceConfig::from_env(&state.env)));
        let (ice_tx, mut ice_rx) = mpsc::unbounded_channel::<IceCandidateEvent>();
        let stop_flag = Arc::new(AtomicBool::new(false));

        // Forward gathered ICE candidates over TeamSpeak 6 `streamsignaling` when connected.
        if let Some(ref ts_stream_id) = stream_id {
            let ice_state = state.clone();
            let ice_stream_id = ts_stream_id.clone();
            tokio::spawn(async move {
                while let Some((viewer_id, candidate, sdp_mid, sdp_mline_index)) =
                    ice_rx.recv().await
                {
                    let payload = encode_ice_candidate_signal(
                        &candidate,
                        sdp_mid.as_deref(),
                        sdp_mline_index,
                    );
                    if let Ok(cmd) = build_stream_signaling_cmd(&ice_stream_id, viewer_id, &payload)
                        && let Err(err) = ice_state.teamspeak.exec_raw_command(cmd).await
                    {
                        tracing::warn!(error = %err, viewer_id, "failed to send ICE candidate via TS6");
                    }
                }
            });
        }

        let controls = super::pipeline::spawn_pipeline(
            state.clone(),
            Arc::clone(&publisher),
            Arc::clone(&stop_flag),
            media_source,
            history_id.clone(),
        )
        .await;
        let controls = match controls {
            Ok(controls) => controls,
            Err(error) => {
                stop_flag.store(true, Ordering::SeqCst);
                if let Some(ref ts_stream_id) = stream_id
                    && let Ok(cmd) = build_stop_stream_cmd(ts_stream_id)
                {
                    let _ = state.teamspeak.exec_raw_command(cmd).await;
                }
                finish_video_history(state, &history_id, "error", Some(&error.to_string()));
                let mut status = self.stop();
                self.inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .state = VideoPlayerState::Error;
                status.state = VideoPlayerState::Error;
                broadcast_video_state(state, &status);
                state.broadcast("video:error", json!({"error":error.to_string()}));
                let np_end = state.now_playing.end_video_session(Some(error.to_string()));
                state.broadcast(
                    "now_playing.error",
                    json!({ "error": error.to_string(), "snapshot": np_end }),
                );
                state.broadcast("now_playing.ended", json!(np_end));
                return Err(error);
            }
        };
        *self.session.lock().await = Some(ActiveBroadcast {
            stream_id: stream_id.clone(),
            publisher,
            ice_tx,
            stop_flag,
            history_id,
            controls,
        });

        let video_id = video.id.clone();
        let status = self.start(video.clone());
        let np_snap = state.now_playing.activate_video_transport(
            crate::domain::now_playing::VideoSessionMeta {
                title: video.title.clone(),
                source: video.provider.clone(),
                requested_by: None,
                duration_ms: secs_to_ms_opt(video.duration),
                state: crate::domain::now_playing::NowPlayingState::Playing,
                transport_ready: true,
            },
        );
        state.broadcast("now_playing.updated", json!(np_snap));
        state.broadcast(
            "video:published",
            json!({ "videoId": video_id, "streamId": stream_id }),
        );
        broadcast_video_state(state, &status);
        state.broadcast("video:started", json!(video));
        state.prefetch.sync(state);
        Ok(status)
    }

    /// Handles incoming `TeamSpeak` 6 stream notifications (`notifystreamstarted`,
    /// `notifyjoinstreamrequest`, `notifystreamsignaling`, `notifystreamclientleft`, `notifystreamstopped`).
    #[allow(clippy::too_many_lines)]
    pub async fn handle_stream_notification(&self, state: &AppState, notif: StreamNotification) {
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
                    let guard = self.session.lock().await;
                    guard.as_ref().and_then(|s| {
                        if s.stream_id.as_deref() == Some(stream_id.as_str()) {
                            Some((Arc::clone(&s.publisher), s.ice_tx.clone()))
                        } else {
                            None
                        }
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
                        .create_offer_for_viewer_with_ice(viewer_client_id, Some(ice_tx))
                        .await
                    {
                        Ok(offer_sdp) => {
                            tracing::info!(
                                viewer_client_id,
                                sdp_bytes = offer_sdp.len(),
                                "sending respondjoinstreamrequest with WebRTC SDP offer"
                            );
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
                            tracing::warn!(error = %err, viewer_client_id, "failed to create WebRTC offer for viewer");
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
                let viewers = publisher.viewer_count().await;
                {
                    let mut guard = self
                        .inner
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.viewers = viewers;
                }
                state.broadcast("video:viewers", json!({ "viewers": viewers }));
                broadcast_video_state(state, &self.status());
            }
            StreamNotification::StreamSignaling {
                stream_id,
                from_client_id,
                json: raw_json,
            } => {
                let publisher = {
                    let guard = self.session.lock().await;
                    guard.as_ref().and_then(|s| {
                        if s.stream_id.as_deref() == Some(stream_id.as_str()) {
                            Some(Arc::clone(&s.publisher))
                        } else {
                            None
                        }
                    })
                };
                let Some(publisher) = publisher else {
                    return;
                };
                match parse_signaling_json(&raw_json) {
                    ParsedSignal::Answer(sdp) => {
                        if let Err(err) = publisher.set_remote_answer(from_client_id, sdp).await {
                            tracing::warn!(error = %err, from_client_id, "failed to apply viewer SDP answer");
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
                            tracing::debug!(error = %err, from_client_id, "failed to add viewer ICE candidate");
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
                    let guard = self.session.lock().await;
                    guard.as_ref().and_then(|s| {
                        if s.stream_id.as_deref() == Some(stream_id.as_str()) {
                            Some(Arc::clone(&s.publisher))
                        } else {
                            None
                        }
                    })
                };
                if let Some(publisher) = publisher {
                    publisher.remove_viewer(viewer_client_id).await;
                    let viewers = publisher.viewer_count().await;
                    {
                        let mut guard = self
                            .inner
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard.viewers = viewers;
                    }
                    state.broadcast("video:viewers", json!({ "viewers": viewers }));
                    broadcast_video_state(state, &self.status());
                }
            }
            StreamNotification::StreamStopped { stream_id, .. } => {
                let matches = {
                    let guard = self.session.lock().await;
                    guard
                        .as_ref()
                        .is_some_and(|s| s.stream_id.as_deref() == Some(stream_id.as_str()))
                };
                if matches {
                    let _ = self.stop_broadcast(state).await;
                }
            }
            StreamNotification::StreamInfo { .. } => {}
        }
    }

    pub async fn stop_broadcast(&self, state: &AppState) -> VideoPlaybackStatus {
        let active = self.session.lock().await.take();
        if let Some(session) = active {
            let _ = session.controls.stop().await;
            session.stop_flag.store(true, Ordering::SeqCst);
            if let Some(ref stream_id) = session.stream_id
                && state.teamspeak.status().connected
                && let Ok(cmd) = build_stop_stream_cmd(stream_id)
            {
                let _ = state.teamspeak.exec_raw_command(cmd).await;
            }
            session.publisher.close_all().await;
            finish_video_history(state, &session.history_id, "stopped", None);
        }
        let status = self.stop();
        let np_end = state.now_playing.end_video_session(None);
        state.broadcast("now_playing.ended", json!(np_end));
        broadcast_video_state(state, &status);
        state.broadcast("video:stopped", json!({}));
        status
    }

    pub async fn seek(&self, state: &AppState, position: f64) -> AppResult<VideoPlaybackStatus> {
        let status = self.status();
        if status.current_video.is_none() || !status.seekable {
            return Err(AppError::conflict("Nenhum vídeo disponível para seek"));
        }
        if !position.is_finite() || position < 0.0 || status.duration.is_some_and(|d| position > d)
        {
            return Err(AppError::bad_request("Posição fora da duração do vídeo"));
        }
        self.control(state, super::pipeline::Control::Seek(position))
            .await
    }

    pub async fn set_volume(&self, state: &AppState, volume: u8) -> AppResult<VideoPlaybackStatus> {
        if volume > 100 {
            return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
        }
        self.control(state, super::pipeline::Control::Volume(volume))
            .await
    }

    pub async fn pause(&self, state: &AppState) -> AppResult<VideoPlaybackStatus> {
        self.control(state, super::pipeline::Control::Pause).await
    }

    pub async fn resume(&self, state: &AppState) -> AppResult<VideoPlaybackStatus> {
        self.control(state, super::pipeline::Control::Resume).await
    }

    async fn control(
        &self,
        state: &AppState,
        command: super::pipeline::Control,
    ) -> AppResult<VideoPlaybackStatus> {
        let controls = self
            .session
            .lock()
            .await
            .as_ref()
            .map(|s| s.controls.clone());
        if let Some(controls) = controls {
            controls.request(command).await?;
        } else {
            self.apply_control(command)?;
        }
        let status = self.status();
        broadcast_video_state(state, &status);
        if let Some(np_snap) = state.now_playing.update_video_state(
            map_video_state(status.state),
            secs_to_ms_opt(status.position),
            status.duration.and_then(secs_to_ms_opt),
            Some(status.viewers),
        ) {
            state.broadcast("now_playing.updated", json!(np_snap));
        }
        match command {
            super::pipeline::Control::Pause=>state.broadcast("video:paused",json!(status)),
            super::pipeline::Control::Resume=>state.broadcast("video:resumed",json!(status)),
            super::pipeline::Control::Seek(_)=>state.broadcast("video:progress",json!({"videoId":status.current_video.as_ref().map(|v|&v.id),"position":status.position,"duration":status.duration})),
            _=>{}
        }
        Ok(status)
    }

    pub(super) fn apply_control(&self, command: super::pipeline::Control) -> AppResult<()> {
        use super::pipeline::Control;
        let mut status = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match command {
            Control::Pause if status.state == VideoPlayerState::Playing => {
                status.state = VideoPlayerState::Paused;
            }
            Control::Resume if status.state == VideoPlayerState::Paused => {
                status.state = VideoPlayerState::Playing;
            }
            Control::Pause | Control::Resume => {
                return Err(AppError::conflict(
                    "Estado de reprodução incompatível com o comando",
                ));
            }
            Control::Seek(position) => status.position = position,
            Control::Volume(volume) => status.volume = volume,
            Control::Stop => {}
        }
        Ok(())
    }

    pub(super) fn progress(&self, position: f64) {
        let mut status = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if status.state == VideoPlayerState::Playing {
            status.position = status
                .duration
                .map_or(position, |duration| position.min(duration));
        }
    }

    pub(super) async fn pipeline_finished(
        &self,
        state: &AppState,
        flag: &Arc<AtomicBool>,
        history: &str,
        error: Option<String>,
    ) {
        let active = {
            let mut guard = self.session.lock().await;
            if guard
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(&s.stop_flag, flag))
            {
                guard.take()
            } else {
                None
            }
        };
        let Some(session) = active else {
            return;
        };
        flag.store(true, Ordering::SeqCst);
        session.publisher.close_all().await;
        if let Some(id) = session.stream_id
            && state.teamspeak.status().connected
            && let Ok(cmd) = build_stop_stream_cmd(&id)
        {
            let _ = state.teamspeak.exec_raw_command(cmd).await;
        }
        finish_video_history(
            state,
            history,
            if error.is_some() {
                "error"
            } else {
                "completed"
            },
            error.as_deref(),
        );
        let video = self.status().current_video;
        let mut status = self.stop();
        let np_end = state.now_playing.end_video_session(error.clone());
        if let Some(error) = error {
            tracing::warn!(%error, "Video pipeline failed");
            self.inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .state = VideoPlayerState::Error;
            status.state = VideoPlayerState::Error;
            state.broadcast("video:error", json!({"error":error}));
            state.broadcast(
                "now_playing.error",
                json!({ "error": error, "snapshot": np_end }),
            );
            state.broadcast("now_playing.ended", json!(np_end));
            broadcast_video_state(state, &status);
            state.prefetch.sync(state);
        } else {
            state.broadcast("video:ended", json!(video));
            state.broadcast("now_playing.ended", json!(np_end));
            broadcast_video_state(state, &status);
            // Automatically advance to the next queued video (consuming any prefetched stream).
            if let Ok(Some(next_record)) =
                MediaQueueRepository::new(state.db.clone()).take_next_video()
                && let Ok(next_item) = serde_json::from_value::<VideoItem>(next_record.payload)
            {
                state.broadcast("video:queue", json!({}));
                spawn_next_queued_video(state.clone(), next_item);
            } else {
                state.prefetch.sync(state);
            }
        }
    }

    pub fn update_torrent_metrics(&self, metrics: Option<TorrentPlaybackMetrics>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.torrent = metrics;
    }

    pub fn stop(&self) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.state = VideoPlayerState::Idle;
        guard.current_video = None;
        guard.position = 0.0;
        guard.duration = None;
        guard.viewers = 0;
        guard.seekable = false;
        guard.torrent = None;
        guard.clone()
    }

    /// Creates a browser WebRTC SDP offer reusing the active `StreamForge` video publisher.
    /// Browser viewer IDs live in an isolated high-bit namespace (`1 << 62`) so they never
    /// collide with `TeamSpeak` client IDs or interfere with `TeamSpeak` signaling.
    pub async fn create_browser_offer(&self, state: &AppState) -> AppResult<(String, u64, String)> {
        let publisher = {
            let guard = self.session.lock().await;
            guard.as_ref().map(|s| Arc::clone(&s.publisher))
        };
        let Some(publisher) = publisher else {
            return Err(AppError::conflict(
                "Nenhuma transmissão de vídeo ativa para o navegador",
            ));
        };
        let viewer_id = state.now_playing.next_browser_viewer_id();
        let offer_sdp = publisher.create_offer_for_viewer(viewer_id).await?;
        let viewers = publisher.viewer_count().await;
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.viewers = viewers;
        }
        let status = self.status();
        let _ = state.now_playing.update_video_state(
            map_video_state(status.state),
            secs_to_ms_opt(status.position),
            status.duration.and_then(secs_to_ms_opt),
            Some(viewers),
        );
        let session_id = state.now_playing.snapshot().session_id.unwrap_or_default();
        Ok((session_id, viewer_id, offer_sdp))
    }

    /// Applies the browser's SDP answer for an existing browser WebRTC viewer.
    pub async fn apply_browser_answer(&self, viewer_id: u64, answer_sdp: String) -> AppResult<()> {
        let publisher = {
            let guard = self.session.lock().await;
            guard.as_ref().map(|s| Arc::clone(&s.publisher))
        };
        let Some(publisher) = publisher else {
            return Err(AppError::conflict(
                "Nenhuma transmissão de vídeo ativa para aplicar resposta SDP",
            ));
        };
        publisher.set_remote_answer(viewer_id, answer_sdp).await
    }

    /// Adds a browser trickle ICE candidate to the active `StreamForge` publisher.
    pub async fn add_browser_ice_candidate(
        &self,
        viewer_id: u64,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> AppResult<()> {
        let publisher = {
            let guard = self.session.lock().await;
            guard.as_ref().map(|s| Arc::clone(&s.publisher))
        };
        let Some(publisher) = publisher else {
            return Err(AppError::conflict(
                "Nenhuma transmissão de vídeo ativa para candidato ICE",
            ));
        };
        publisher
            .add_ice_candidate(viewer_id, candidate, sdp_mid, sdp_mline_index)
            .await
    }

    /// Disconnects a browser WebRTC viewer and releases its peer connection resources.
    pub async fn remove_browser_viewer(&self, state: &AppState, viewer_id: u64) -> usize {
        let publisher = {
            let guard = self.session.lock().await;
            guard.as_ref().map(|s| Arc::clone(&s.publisher))
        };
        let Some(publisher) = publisher else {
            return 0;
        };
        publisher.remove_viewer(viewer_id).await;
        let viewers = publisher.viewer_count().await;
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.viewers = viewers;
        }
        let status = self.status();
        let _ = state.now_playing.update_video_state(
            map_video_state(status.state),
            secs_to_ms_opt(status.position),
            status.duration.and_then(secs_to_ms_opt),
            Some(viewers),
        );
        viewers
    }

    pub fn set_repeat(&self, repeat: Option<RepeatMode>) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.repeat = repeat.unwrap_or_else(|| guard.repeat.next());
        guard.clone()
    }
}

fn spawn_next_queued_video(state: AppState, next_item: VideoItem) {
    let fut: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
        Box::pin(async move {
            if let Err(err) = state.video_player.start_broadcast(&state, next_item).await {
                tracing::warn!(error = %err, "failed to auto-start next queued video");
            }
        });
    tokio::spawn(fut);
}

pub(super) enum BroadcastMediaSource {
    LocalFile { path: String, codec: Option<String> },
    YouTubeUrl(String),
    TorrentStream(TorrentHttpStream),
}

async fn resolve_broadcast_media(
    state: &AppState,
    video: &VideoItem,
) -> AppResult<BroadcastMediaSource> {
    if let Some(prefetched) = state
        .prefetch
        .take_video_media(&video_prefetch_key(video))
        .await
    {
        match prefetched {
            PrefetchedVideoMedia::TorrentStream(stream) => {
                tracing::info!(video_id = %video.id, "using pre-fetched torrent stream for instant playback");
                return Ok(BroadcastMediaSource::TorrentStream(stream));
            }
            PrefetchedVideoMedia::LocalFile(path) => {
                let codec = if state.capabilities.supports("software.ffprobe.version") {
                    crate::infrastructure::video_probe::probe_video(std::path::Path::new(&path))
                        .await
                        .ok()
                        .and_then(|info| info.codec)
                } else {
                    None
                };
                return Ok(BroadcastMediaSource::LocalFile { path, codec });
            }
            PrefetchedVideoMedia::YouTubePipe(mut pipe) => {
                let _ = pipe.child.start_kill();
            }
        }
    }

    match video.provider.as_str() {
        "local" => {
            let repo = VideoRepository::new(state.db.clone());
            let stored = repo
                .get(&video.id)?
                .ok_or_else(|| AppError::not_found("Vídeo local não encontrado"))?;
            let path = state.env.storage.videos_dir.join(&stored.stored_filename);
            assert_scoped_path(&state.env.storage.videos_dir, &path)?;
            let codec = if state.capabilities.supports("software.ffprobe.version") {
                crate::infrastructure::video_probe::probe_video(&path)
                    .await
                    .ok()
                    .and_then(|info| info.codec)
            } else {
                None
            };
            Ok(BroadcastMediaSource::LocalFile {
                path: path.to_string_lossy().into_owned(),
                codec,
            })
        }
        "youtube" => {
            let url = video
                .source_url
                .as_deref()
                .ok_or_else(|| AppError::bad_request("sourceUrl ausente para vídeo do YouTube"))?;
            let (_id, canonical) = normalize_youtube_video_url(url)?;
            Ok(BroadcastMediaSource::YouTubeUrl(canonical))
        }
        "torrent" => {
            let source = state.torrent.get_source(&video.id)?;
            let magnet = source
                .as_ref()
                .map(|s| s.magnet.clone())
                .or_else(|| video.source_url.clone())
                .ok_or_else(|| AppError::bad_request("Magnet link ausente para vídeo torrent"))?;
            let file_idx = source
                .as_ref()
                .and_then(|s| usize::try_from(s.file_index).ok());
            let stream = state.torrent.open_http_stream(&magnet, file_idx).await?;
            Ok(BroadcastMediaSource::TorrentStream(stream))
        }
        _ => Err(AppError::bad_request("Provedor de vídeo não suportado")),
    }
}

pub(super) fn select_hardware_decoder(
    capabilities: &crate::infrastructure::hardware::capabilities::HardwareCapabilities,
    failed: &std::collections::HashSet<String>,
    codec: &str,
) -> Option<(&'static str, &'static str)> {
    [
        ("videotoolbox", "videotoolbox_vld"),
        ("qsv", "qsv"),
        ("vaapi", "vaapi"),
        ("cuda", "cuda"),
    ]
    .into_iter()
    .find(|(accelerator, _)| {
        capabilities.supports(&format!("media.decoding.{codec}.{accelerator}"))
            && !failed.contains(&format!("decoder.{accelerator}"))
    })
}

pub(super) fn can_use_vp8_hardware(
    capabilities: &crate::infrastructure::hardware::capabilities::HardwareCapabilities,
    failed: &std::collections::HashSet<String>,
    replayable: bool,
) -> bool {
    replayable
        && capabilities.supports("media.encoding.vp8_v4l2m2m")
        && !failed.contains("vp8_v4l2m2m")
}

/// Broadcasts `video:torrent` telemetry matching the frontend `TorrentStats` contract.
pub(super) fn broadcast_torrent_metrics(
    state: &AppState,
    video_id: &str,
    metrics: &TorrentPlaybackMetrics,
) {
    state.broadcast(
        "video:torrent",
        json!({
            "videoId": video_id,
            "peers": metrics.peers,
            "downloadBytesPerSecond": metrics.download_bytes_per_second,
            "receivedBytes": metrics.received_bytes,
            "bufferBytes": metrics.buffer_bytes,
            "bufferSeconds": metrics.buffer_seconds,
            "temporaryBytes": metrics.temporary_bytes,
            "cacheBytes": metrics.cache_bytes,
            "swarm": metrics.swarm,
        }),
    );
}

fn broadcast_video_state(state: &AppState, status: &VideoPlaybackStatus) {
    if let Ok(mut val) = serde_json::to_value(status)
        && let Some(obj) = val.as_object_mut()
    {
        if let Some(s) = obj.get("state").and_then(serde_json::Value::as_str) {
            obj.insert("state".to_owned(), json!(s.to_ascii_lowercase()));
        }
        state.broadcast("video:state", val);
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn secs_to_ms_opt(secs: f64) -> Option<u64> {
    (secs.is_finite() && secs > 0.0).then(|| (secs * 1000.0).round() as u64)
}

const fn map_video_state(state: VideoPlayerState) -> crate::domain::now_playing::NowPlayingState {
    use crate::domain::now_playing::NowPlayingState;
    match state {
        VideoPlayerState::Idle | VideoPlayerState::Stopped => NowPlayingState::Idle,
        VideoPlayerState::Connecting => NowPlayingState::Connecting,
        VideoPlayerState::Buffering => NowPlayingState::Buffering,
        VideoPlayerState::Playing => NowPlayingState::Playing,
        VideoPlayerState::Paused => NowPlayingState::Paused,
        VideoPlayerState::Error => NowPlayingState::Error,
    }
}

fn record_video_history_start(state: &AppState, video: &VideoItem) -> String {
    let history_repo =
        crate::infrastructure::repositories::history::HistoryRepository::new(state.db.clone());
    let video_val = serde_json::to_value(video).unwrap_or_else(|_| json!({ "title": video.title }));
    #[allow(clippy::cast_possible_truncation)]
    let duration_ms = (video.duration.is_finite() && video.duration > 0.0)
        .then(|| (video.duration * 1000.0).round() as i64);
    let entry = crate::domain::history::NewHistoryEntry {
        category: crate::domain::history::HistoryCategory::Video,
        action: "video.play".to_owned(),
        status: crate::domain::history::HistoryStatus::Playing,
        title: video.title.clone(),
        resource_id: Some(video.id.clone()),
        queue_item_id: None,
        correlation_id: None,
        requested_by: "web".to_owned(),
        requested_name: Some("admin".to_owned()),
        source: crate::domain::history::HistorySource::Web,
        channel_id: state.teamspeak.status().channel_id,
        provider: Some(video.provider.clone()),
        error_message: None,
        metadata: crate::domain::history::HistoryMetadata::Video {
            video: video_val,
            duration_ms,
            command_name: None,
        },
    };
    history_repo
        .record(&entry)
        .unwrap_or_else(|_| Uuid::now_v7().to_string())
}

fn finish_video_history(state: &AppState, id: &str, status: &str, error: Option<&str>) {
    let history_repo =
        crate::infrastructure::repositories::history::HistoryRepository::new(state.db.clone());
    let next = status
        .parse::<crate::domain::history::HistoryStatus>()
        .unwrap_or(crate::domain::history::HistoryStatus::Stopped);
    let _ = history_repo.transition(id, next, error);
}

#[cfg(test)]
mod capability_selection_tests {
    use super::can_use_vp8_hardware;
    use crate::infrastructure::hardware::capabilities::HardwareCapabilities;
    #[test]
    fn mandatory_vp8_never_selects_h264_acceleration() {
        let registry = HardwareCapabilities::test_fixture(&[("media.encoding.h264_nvenc", true)]);
        assert!(!can_use_vp8_hardware(
            &registry,
            &std::collections::HashSet::new(),
            true
        ));
    }
    #[test]
    fn unavailable_failed_and_non_replayable_sources_use_software() {
        let registry = HardwareCapabilities::test_fixture(&[("media.encoding.vp8_v4l2m2m", true)]);
        let mut failed = std::collections::HashSet::new();
        assert!(can_use_vp8_hardware(&registry, &failed, true));
        assert!(!can_use_vp8_hardware(&registry, &failed, false));
        failed.insert("vp8_v4l2m2m".into());
        assert!(!can_use_vp8_hardware(&registry, &failed, true));
        let unavailable =
            HardwareCapabilities::test_fixture(&[("media.encoding.vp8_v4l2m2m", false)]);
        assert!(!can_use_vp8_hardware(
            &unavailable,
            &std::collections::HashSet::new(),
            true
        ));
    }
    #[test]
    fn hardware_decoder_matches_input_codec_and_session_failures() {
        let registry = HardwareCapabilities::test_fixture(&[("media.decoding.h264.cuda", true)]);
        let mut failed = std::collections::HashSet::new();
        assert_eq!(
            super::select_hardware_decoder(&registry, &failed, "h264"),
            Some(("cuda", "cuda"))
        );
        assert_eq!(
            super::select_hardware_decoder(&registry, &failed, "vp8"),
            None
        );
        failed.insert("decoder.cuda".into());
        assert_eq!(
            super::select_hardware_decoder(&registry, &failed, "h264"),
            None
        );
    }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod playback_control_tests;
