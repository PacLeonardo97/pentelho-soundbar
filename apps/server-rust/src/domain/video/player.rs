use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::config::constants::{
    VIDEO_DEFAULT_BITRATE_KBPS, VIDEO_DEFAULT_FPS, VIDEO_DEFAULT_HEIGHT, VIDEO_DEFAULT_WIDTH,
};
use crate::domain::audio::playback::RepeatMode;
use crate::domain::history::MediaTarget;
use crate::domain::media::VideoSessionInfo;
use crate::domain::prefetch::{PrefetchedVideoMedia, video_prefetch_key};
use crate::domain::torrent::engine::{TorrentHttpStream, TorrentPlaybackMetrics};
use crate::infrastructure::media::webm_stream::{
    LiveWebmStream, LiveWebmSubscription, WebmStreamMetrics,
};
use crate::infrastructure::media::webrtc_publisher::{ConsumerKind, IceConfig, WebRtcPublisher};
use crate::infrastructure::music_provider::normalize_youtube_video_url;
use crate::infrastructure::repositories::queue::MediaQueueRepository;
use crate::infrastructure::repositories::video::{VideoItem, VideoRepository};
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VideoAdapterVolumeMap {
    pub teamspeak: u8,
    pub discord: u8,
    pub web: u8,
}

impl VideoAdapterVolumeMap {
    #[must_use]
    pub const fn uniform(value: u8) -> Self {
        let clamped = if value > 100 { 100 } else { value };
        Self {
            teamspeak: clamped,
            discord: clamped,
            web: clamped,
        }
    }

    #[must_use]
    pub const fn get(&self, target: MediaTarget) -> u8 {
        match target {
            MediaTarget::TeamSpeak => self.teamspeak,
            MediaTarget::Discord => self.discord,
            MediaTarget::Web => self.web,
        }
    }

    pub fn set(&mut self, target: MediaTarget, value: u8) -> u8 {
        let clamped = value.min(100);
        match target {
            MediaTarget::TeamSpeak => self.teamspeak = clamped,
            MediaTarget::Discord => self.discord = clamped,
            MediaTarget::Web => self.web = clamped,
        }
        clamped
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VideoPlaybackStatus {
    pub state: VideoPlayerState,
    pub available: bool,
    pub current_video: Option<VideoItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<MediaTarget>,
    pub position: f64,
    pub duration: Option<f64>,
    pub volume: u8,
    pub volumes_by_target: VideoAdapterVolumeMap,
    pub viewers: usize,
    pub resolution: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub seekable: bool,
    pub repeat: RepeatMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torrent: Option<TorrentPlaybackMetrics>,
}

struct ActiveBroadcast {
    session_id: String,
    target: MediaTarget,
    publisher: Arc<WebRtcPublisher>,
    media_stream: Arc<LiveWebmStream>,
    stop_flag: Arc<AtomicBool>,
    history_id: String,
    controls: super::pipeline::PipelineHandle,
}

#[derive(Clone)]
pub struct VideoPlayerService {
    inner: Arc<RwLock<VideoPlaybackStatus>>,
    session: Arc<Mutex<Option<ActiveBroadcast>>>,
}

impl VideoPlayerService {
    pub fn new(available: bool, volume: u8) -> Self {
        let clamped = volume.min(100);
        Self {
            inner: Arc::new(RwLock::new(VideoPlaybackStatus {
                state: VideoPlayerState::Idle,
                available,
                current_video: None,
                target: None,
                position: 0.0,
                duration: None,
                volume: clamped,
                volumes_by_target: VideoAdapterVolumeMap::uniform(clamped),
                viewers: 0,
                resolution: format!("{VIDEO_DEFAULT_WIDTH}x{VIDEO_DEFAULT_HEIGHT}"),
                fps: VIDEO_DEFAULT_FPS,
                bitrate_kbps: VIDEO_DEFAULT_BITRATE_KBPS,
                seekable: false,
                repeat: RepeatMode::Off,
                torrent: None,
            })),
            session: Arc::new(Mutex::new(None)),
        }
    }

    pub fn load_persisted_volumes(&self, db: &crate::infrastructure::db::Database) {
        if let Ok(rows) = db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT target_adapter, volume FROM adapter_volumes WHERE media_kind = 'video'",
            )?;
            let mapped = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(mapped)
        }) {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (target_raw, vol_raw) in rows {
                let target = crate::domain::history::MediaTarget::from_str_lossy(&target_raw);
                let vol = u8::try_from(vol_raw.clamp(0, 100)).unwrap_or(50);
                guard.volumes_by_target.set(target, vol);
            }
            guard.volume = guard.volumes_by_target.teamspeak;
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

    /// Resolves the media source, starts the platform-agnostic `StreamForge` WebRTC VP8+Opus
    /// pipeline, publishes the session for browser/app consumers, and attaches `TeamSpeak` 6
    /// as an independent, fault-isolated output adapter.
    pub async fn start_broadcast(
        &self,
        state: &AppState,
        video: VideoItem,
    ) -> AppResult<VideoPlaybackStatus> {
        self.start_broadcast_for(state, video, crate::domain::history::MediaTarget::TeamSpeak)
            .await
    }

    #[allow(clippy::too_many_lines)]
    pub async fn start_broadcast_for(
        &self,
        state: &AppState,
        mut video: VideoItem,
        target: MediaTarget,
    ) -> AppResult<VideoPlaybackStatus> {
        if !state.settings.application().video_enabled {
            return Err(AppError::service_unavailable(
                "Transmissão de vídeo desativada nas configurações",
            ));
        }

        // Stop any existing broadcast cleanly before starting a new one.
        let _ = self.stop_broadcast(state).await;

        let initial_torrent_metrics =
            (video.provider == "torrent").then(|| TorrentPlaybackMetrics {
                swarm: "resolving_metadata".to_owned(),
                ..Default::default()
            });
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.current_video = Some(video.clone());
            guard.target = Some(target);
            guard.duration = (video.duration > 0.0).then_some(video.duration);
            guard.seekable = video.duration > 0.0;
            guard.position = 0.0;
            guard.viewers = 0;
            guard.volume = guard.volumes_by_target.get(target);
            guard.state = VideoPlayerState::Connecting;
            guard.torrent.clone_from(&initial_torrent_metrics);
        }
        broadcast_video_state(state, &self.status());
        if let Some(ref metrics) = initial_torrent_metrics {
            broadcast_torrent_metrics(state, &video.id, metrics);
        }
        let np_connecting =
            state
                .now_playing
                .start_video_session(crate::domain::now_playing::VideoSessionMeta {
                    title: video.title.clone(),
                    source: video.provider.clone(),
                    target: Some(target),
                    requested_by: None,
                    duration_ms: secs_to_ms_opt(video.duration),
                    state: crate::domain::now_playing::NowPlayingState::Connecting,
                    transport_ready: false,
                });
        state.broadcast("now_playing.started", json!(np_connecting));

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
        if (video.duration <= 0.0 || video.fps <= 0.0 || video.width == 0 || video.height == 0)
            && let BroadcastMediaSource::TorrentStream(stream) = &media_source
        {
            match stream.probe().await {
                Ok(info) => {
                    if video.duration <= 0.0 && info.duration_secs > 0.0 {
                        video.duration = info.duration_secs;
                    }
                    if video.fps <= 0.0
                        && let Some(fps) = info.fps.filter(|fps| fps.is_finite() && *fps > 0.0)
                    {
                        video.fps = fps;
                    }
                    if video.width == 0
                        && let Some(width) = info.width
                    {
                        video.width = i64::from(width);
                    }
                    if video.height == 0
                        && let Some(height) = info.height
                    {
                        video.height = i64::from(height);
                    }
                    tracing::debug!(
                        video_id = %video.id,
                        duration_secs = info.duration_secs,
                        fps = ?info.fps,
                        bitrate_bps = ?info.bitrate_bps,
                        pixel_format = ?info.pixel_format,
                        profile = ?info.profile,
                        is_hdr = info.is_hdr,
                        audio_language = ?info.audio_language,
                        audio_channel_layout = ?info.audio_channel_layout,
                        "Probed torrent media track metadata via StreamForge"
                    );
                }
                Err(error) => {
                    tracing::warn!(%error,"Torrent media duration unavailable; seek remains disabled");
                }
            }
        }
        let history_id = record_video_history_start(state, &video, target);

        let publisher = Arc::new(WebRtcPublisher::new(IceConfig::from_env(&state.env)));
        let media_stream = Arc::new(LiveWebmStream::new(
            VIDEO_DEFAULT_WIDTH,
            VIDEO_DEFAULT_HEIGHT,
        ));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let controls = super::pipeline::spawn_pipeline(
            state.clone(),
            Arc::clone(&publisher),
            Arc::clone(&media_stream),
            Arc::clone(&stop_flag),
            media_source,
            history_id.clone(),
        )
        .await;
        let controls = match controls {
            Ok(controls) => controls,
            Err(error) => {
                stop_flag.store(true, Ordering::SeqCst);
                media_stream.close();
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
        let np_snap = state.now_playing.activate_video_transport(
            crate::domain::now_playing::VideoSessionMeta {
                title: video.title.clone(),
                source: video.provider.clone(),
                target: Some(target),
                requested_by: None,
                duration_ms: secs_to_ms_opt(video.duration),
                state: crate::domain::now_playing::NowPlayingState::Playing,
                transport_ready: true,
            },
        );
        let session_id = np_snap
            .session_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        *self.session.lock().await = Some(ActiveBroadcast {
            session_id: session_id.clone(),
            target,
            publisher: Arc::clone(&publisher),
            media_stream: Arc::clone(&media_stream),
            stop_flag,
            history_id,
            controls,
        });

        let status = self.start(video.clone());
        state.broadcast("now_playing.updated", json!(np_snap));
        broadcast_video_state(state, &status);
        state.broadcast("video:started", json!(video));
        state.media_video.notify_session_started(VideoSessionInfo {
            session_id,
            title: video.title,
            target,
            publisher,
            media_stream,
        });
        state.prefetch.sync(state);
        Ok(status)
    }

    /// Synchronizes total and per-consumer viewer counts after any adapter joins or leaves.
    pub async fn sync_viewer_counts(&self, state: &AppState, publisher: &WebRtcPublisher) {
        let stream_viewers = {
            let guard = self.session.lock().await;
            guard.as_ref().map_or(0, |s| s.media_stream.viewer_count())
        };
        let total_viewers = publisher.viewer_count().await + stream_viewers;
        let browser_viewers = publisher.viewer_count_by(ConsumerKind::Browser);
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.viewers = total_viewers;
        }
        let status = self.status();
        let _ = state.now_playing.update_video_state(
            map_video_state(status.state),
            secs_to_ms_opt(status.position),
            status.duration.and_then(secs_to_ms_opt),
            Some(browser_viewers),
        );
        state.broadcast("video:viewers", json!({ "viewers": total_viewers }));
        broadcast_video_state(state, &status);
    }

    /// Refreshes total viewer count when an external stream consumer connects or disconnects.
    pub async fn refresh_viewer_counts(&self, state: &AppState) {
        let publisher = {
            let guard = self.session.lock().await;
            guard.as_ref().map(|s| Arc::clone(&s.publisher))
        };
        if let Some(publisher) = publisher {
            self.sync_viewer_counts(state, &publisher).await;
        }
    }

    /// Subscribes an authenticated private viewer to the active live `WebM` stream
    /// without starting any duplicate encoder or pipeline.
    pub async fn subscribe_active_webm_stream(&self) -> Option<(String, LiveWebmSubscription)> {
        let guard = self.session.lock().await;
        let session = guard.as_ref()?;
        let sub = session.media_stream.subscribe()?;
        Some((session.session_id.clone(), sub))
    }

    /// Returns real server-side `WebM` muxer metrics for the active video session.
    pub async fn active_webm_metrics(&self) -> Option<WebmStreamMetrics> {
        let guard = self.session.lock().await;
        guard.as_ref().map(|s| s.media_stream.metrics())
    }

    pub async fn stop_broadcast(&self, state: &AppState) -> VideoPlaybackStatus {
        let active = self.session.lock().await.take();
        if let Some(session) = active {
            state
                .media_video
                .notify_session_ended(&session.session_id)
                .await;
            let _ = session.controls.stop().await;
            session.stop_flag.store(true, Ordering::SeqCst);
            session.media_stream.close();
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
        self.set_volume_for(
            state,
            volume,
            crate::domain::history::MediaTarget::TeamSpeak,
        )
        .await
    }

    pub async fn set_volume_for(
        &self,
        state: &AppState,
        volume: u8,
        target: MediaTarget,
    ) -> AppResult<VideoPlaybackStatus> {
        if volume > 100 {
            return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
        }
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.volumes_by_target.set(target, volume);
        }
        let _ = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO adapter_volumes (media_kind, target_adapter, volume, updated_at) \
                 VALUES ('video', ?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
                 ON CONFLICT(media_kind, target_adapter) DO UPDATE SET \
                   volume = excluded.volume, \
                   updated_at = excluded.updated_at",
                rusqlite::params![target.as_str(), i64::from(volume)],
            )?;
            Ok(())
        });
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
        state
            .media_video
            .notify_session_ended(&session.session_id)
            .await;
        session.media_stream.close();
        session.publisher.close_all().await;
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
            // Automatically advance to the next queued video strictly for the same target.
            let repeat_mode = self.status().repeat;
            if repeat_mode == RepeatMode::One
                && let Some(replay_video) = video.clone()
            {
                spawn_next_queued_video(state.clone(), replay_video, session.target);
            } else if let Ok(Some(next_record)) = MediaQueueRepository::new(state.db.clone())
                .take_next_video_for(Some(session.target))
                && let Ok(next_item) = serde_json::from_value::<VideoItem>(next_record.payload)
            {
                state.broadcast("video:queue", json!({}));
                spawn_next_queued_video(state.clone(), next_item, next_record.target_adapter);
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
        guard.target = None;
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
        let offer_sdp = publisher
            .create_offer_for_consumer(viewer_id, ConsumerKind::Browser, None)
            .await?;
        self.sync_viewer_counts(state, &publisher).await;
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
        self.sync_viewer_counts(state, &publisher).await;
        publisher.viewer_count_by(ConsumerKind::Browser)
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

fn spawn_next_queued_video(state: AppState, next_item: VideoItem, target: MediaTarget) {
    let fut: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> = Box::pin(
        async move {
            if let Err(err) = state
                .video_player
                .start_broadcast_for(&state, next_item, target)
                .await
            {
                tracing::warn!(error = %err, target = target.as_str(), "failed to auto-start next queued video");
            }
        },
    );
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

fn record_video_history_start(
    state: &AppState,
    video: &VideoItem,
    target_adapter: crate::domain::history::MediaTarget,
) -> String {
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
        target_adapter,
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
pub(super) mod playback_control_tests;
