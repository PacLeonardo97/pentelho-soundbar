use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::config::constants::{
    VIDEO_DEFAULT_BITRATE_KBPS, VIDEO_DEFAULT_FPS, VIDEO_DEFAULT_HEIGHT, VIDEO_DEFAULT_WIDTH,
};
use crate::domain::audio::playback::RepeatMode;
use crate::infrastructure::repositories::video::VideoItem;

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
}

#[derive(Clone)]
pub struct VideoPlayerService {
    inner: Arc<RwLock<VideoPlaybackStatus>>,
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
            })),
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

    pub fn seek(&self, position: f64) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.position = position.max(0.0);
        guard.clone()
    }

    pub fn set_volume(&self, volume: u8) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.volume = volume.min(100);
        guard.clone()
    }

    pub fn pause(&self) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.current_video.is_some() {
            guard.state = VideoPlayerState::Paused;
        }
        guard.clone()
    }

    pub fn resume(&self) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.current_video.is_some() {
            guard.state = VideoPlayerState::Playing;
        }
        guard.clone()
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
        guard.seekable = false;
        guard.clone()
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
