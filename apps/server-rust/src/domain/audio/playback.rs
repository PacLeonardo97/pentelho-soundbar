use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::queue::{
    MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
};
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    Off,
    One,
    All,
}

impl RepeatMode {
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::One,
            Self::One => Self::All,
            Self::All => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackItem {
    pub id: String,
    pub sound_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_id: Option<i64>,
    pub requested_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_name: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStatus {
    pub current: Option<PlaybackItem>,
    pub progress_ms: u64,
    pub volume: u8,
    pub music_volume: u8,
    pub paused: bool,
    pub repeat: RepeatMode,
}

struct PlaybackInner {
    current: Option<PlaybackItem>,
    previous: Vec<PlaybackItem>,
    progress_ms: u64,
    volume: u8,
    music_volume: u8,
    paused: bool,
    repeat: RepeatMode,
    cooldowns: HashMap<String, Instant>,
}

#[derive(Clone)]
pub struct PlaybackManager {
    db: Database,
    inner: Arc<RwLock<PlaybackInner>>,
}

impl PlaybackManager {
    pub fn new(db: Database, volume: u8, music_volume: u8) -> Self {
        Self {
            db,
            inner: Arc::new(RwLock::new(PlaybackInner {
                current: None,
                previous: Vec::new(),
                progress_ms: 0,
                volume: volume.min(100),
                music_volume: music_volume.min(100),
                paused: false,
                repeat: RepeatMode::Off,
                cooldowns: HashMap::new(),
            })),
        }
    }

    pub fn queue_repo(&self) -> MediaQueueRepository {
        MediaQueueRepository::new(self.db.clone())
    }

    pub fn status(&self) -> PlaybackStatus {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        PlaybackStatus {
            current: guard.current.clone(),
            progress_ms: guard.progress_ms,
            volume: guard.volume,
            music_volume: guard.music_volume,
            paused: guard.paused,
            repeat: guard.repeat,
        }
    }

    pub fn enqueue_sound(
        &self,
        sound_id: i64,
        command_id: Option<i64>,
        requested_by: String,
        requested_name: Option<String>,
        source: String,
    ) -> AppResult<PlaybackItem> {
        let item = PlaybackItem {
            id: Uuid::new_v4().to_string(),
            sound_id,
            music_id: None,
            command_id,
            requested_by: requested_by.clone(),
            requested_name: requested_name.clone(),
            source: source.clone(),
            title: None,
        };
        let record = MediaQueueRecord {
            id: item.id.clone(),
            kind: "sound".to_owned(),
            payload: json!({ "soundId": sound_id }),
            request: MediaQueueRequestContext {
                requested_by,
                requested_name,
                source,
                command_name: None,
                command_id,
            },
        };
        self.queue_repo()
            .add(&record, false, MAX_UNIFIED_QUEUE_SIZE)?;
        Ok(item)
    }

    pub fn enqueue_music(
        &self,
        music_id: i64,
        requested_by: String,
        requested_name: Option<String>,
        source: String,
    ) -> AppResult<PlaybackItem> {
        let item = PlaybackItem {
            id: Uuid::new_v4().to_string(),
            sound_id: 0,
            music_id: Some(music_id),
            command_id: None,
            requested_by: requested_by.clone(),
            requested_name: requested_name.clone(),
            source: source.clone(),
            title: None,
        };
        let record = MediaQueueRecord {
            id: item.id.clone(),
            kind: "music".to_owned(),
            payload: json!({ "musicId": music_id }),
            request: MediaQueueRequestContext {
                requested_by,
                requested_name,
                source,
                command_name: None,
                command_id: None,
            },
        };
        self.queue_repo()
            .add(&record, false, MAX_UNIFIED_QUEUE_SIZE)?;
        Ok(item)
    }

    pub fn check_and_record_cooldown(
        &self,
        command_id: i64,
        uid: &str,
        cooldown_seconds: i64,
    ) -> AppResult<()> {
        if cooldown_seconds <= 0 {
            return Ok(());
        }
        let key = format!("{command_id}:{uid}");
        let now = Instant::now();
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(&until) = guard.cooldowns.get(&key)
            && now < until
        {
            let remaining = until.saturating_duration_since(now).as_secs() + 1;
            return Err(AppError::new(
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                format!("Aguarde {remaining}s"),
            ));
        }
        let secs = u64::try_from(cooldown_seconds).unwrap_or(0);
        guard.cooldowns.insert(key, now + Duration::from_secs(secs));
        Ok(())
    }

    pub fn stop(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(prev) = guard.current.take() {
            guard.previous.push(prev);
        }
        guard.progress_ms = 0;
        guard.paused = false;
    }

    pub fn skip(&self) {
        self.stop();
    }

    pub fn pause(&self) -> bool {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.paused = true;
        guard.paused
    }

    pub fn resume(&self) -> bool {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.paused = false;
        guard.paused
    }

    pub fn set_volume(&self, volume: u8) -> u8 {
        let clamped = volume.min(100);
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.volume = clamped;
        clamped
    }

    pub fn set_music_volume(&self, volume: u8) -> u8 {
        let clamped = volume.min(100);
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.music_volume = clamped;
        clamped
    }

    pub fn cycle_repeat(&self) -> RepeatMode {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.repeat = guard.repeat.next();
        guard.repeat
    }

    pub fn seek(&self, position_ms: u64) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.progress_ms = position_ms;
    }

    pub fn previous(&self) -> bool {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(prev) = guard.previous.pop() {
            guard.current = Some(prev);
            guard.progress_ms = 0;
            guard.paused = false;
            true
        } else {
            false
        }
    }
}
