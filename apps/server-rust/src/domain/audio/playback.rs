use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::process::Command;
use tokio::sync::Notify;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::domain::audio::clock::AudioFrameClock;
use crate::domain::history::MediaTarget;
use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::music::MusicRepository;
use crate::infrastructure::repositories::queue::{
    MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
};
use crate::infrastructure::repositories::soundboard::SoundboardRepository;
use crate::shared::error::{AppError, AppResult};
use crate::shared::security::assert_scoped_path;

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
    #[serde(default)]
    pub target_adapter: MediaTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdapterVolumeMap {
    pub teamspeak: u8,
    pub discord: u8,
    pub web: u8,
}

impl AdapterVolumeMap {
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
pub struct PlaybackStatus {
    pub current: Option<PlaybackItem>,
    pub progress_ms: u64,
    pub volume: u8,
    pub music_volume: u8,
    pub sound_volumes: AdapterVolumeMap,
    pub music_volumes: AdapterVolumeMap,
    pub paused: bool,
    pub repeat: RepeatMode,
}

struct PlaybackInner {
    current: Option<PlaybackItem>,
    previous: Vec<PlaybackItem>,
    progress_ms: u64,
    sound_volumes: AdapterVolumeMap,
    music_volumes: AdapterVolumeMap,
    paused: bool,
    repeat: RepeatMode,
    cooldowns: HashMap<String, Instant>,
}

#[derive(Clone)]
pub struct PlaybackManager {
    db: Database,
    inner: Arc<RwLock<PlaybackInner>>,
    wake: Arc<Notify>,
    stop_flag: Arc<AtomicBool>,
    stop_notify: Arc<Notify>,
}

impl PlaybackManager {
    pub fn new(db: Database, volume: u8, music_volume: u8) -> Self {
        let mut sound_volumes = AdapterVolumeMap::uniform(volume);
        let mut music_volumes = AdapterVolumeMap::uniform(music_volume);
        if let Ok(rows) = db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT media_kind, target_adapter, volume FROM adapter_volumes \
                 WHERE media_kind IN ('sound', 'music')",
            )?;
            let mapped = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(mapped)
        }) {
            for (kind, target_raw, vol_raw) in rows {
                let target = MediaTarget::from_str_lossy(&target_raw);
                let vol = u8::try_from(vol_raw.clamp(0, 100)).unwrap_or(50);
                if kind == "sound" {
                    sound_volumes.set(target, vol);
                } else if kind == "music" {
                    music_volumes.set(target, vol);
                }
            }
        }
        Self {
            db,
            inner: Arc::new(RwLock::new(PlaybackInner {
                current: None,
                previous: Vec::new(),
                progress_ms: 0,
                sound_volumes,
                music_volumes,
                paused: false,
                repeat: RepeatMode::Off,
                cooldowns: HashMap::new(),
            })),
            wake: Arc::new(Notify::new()),
            stop_flag: Arc::new(AtomicBool::new(false)),
            stop_notify: Arc::new(Notify::new()),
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
            volume: guard.sound_volumes.teamspeak,
            music_volume: guard.music_volumes.teamspeak,
            sound_volumes: guard.sound_volumes,
            music_volumes: guard.music_volumes,
            paused: guard.paused,
            repeat: guard.repeat,
        }
    }

    #[must_use]
    pub fn sound_volume_for(&self, target: MediaTarget) -> u8 {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sound_volumes
            .get(target)
    }

    #[must_use]
    pub fn music_volume_for(&self, target: MediaTarget) -> u8 {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .music_volumes
            .get(target)
    }

    pub fn enqueue_sound(
        &self,
        sound_id: i64,
        command_id: Option<i64>,
        requested_by: String,
        requested_name: Option<String>,
        source: String,
    ) -> AppResult<PlaybackItem> {
        self.enqueue_sound_for(
            sound_id,
            command_id,
            requested_by,
            requested_name,
            source,
            MediaTarget::TeamSpeak,
        )
    }

    pub fn enqueue_sound_for(
        &self,
        sound_id: i64,
        command_id: Option<i64>,
        requested_by: String,
        requested_name: Option<String>,
        source: String,
        target_adapter: MediaTarget,
    ) -> AppResult<PlaybackItem> {
        let item = PlaybackItem {
            id: Uuid::now_v7().to_string(),
            sound_id,
            music_id: None,
            command_id,
            requested_by: requested_by.clone(),
            requested_name: requested_name.clone(),
            source: source.clone(),
            target_adapter,
            title: None,
        };
        let record = MediaQueueRecord {
            id: item.id.clone(),
            kind: "sound".to_owned(),
            target_adapter,
            resource_id: Some(sound_id.to_string()),
            provider: Some("soundboard".to_owned()),
            payload: json!({ "soundId": sound_id }),
            request: MediaQueueRequestContext {
                requested_by,
                requested_name,
                source,
                command_name: None,
                command_id,
                channel_id: None,
                correlation_id: None,
            },
        };
        self.queue_repo()
            .add(&record, false, MAX_UNIFIED_QUEUE_SIZE)?;
        self.wake.notify_one();
        Ok(item)
    }

    pub fn enqueue_music(
        &self,
        music_id: i64,
        requested_by: String,
        requested_name: Option<String>,
        source: String,
    ) -> AppResult<PlaybackItem> {
        self.enqueue_music_for(
            music_id,
            requested_by,
            requested_name,
            source,
            MediaTarget::TeamSpeak,
        )
    }

    pub fn enqueue_music_for(
        &self,
        music_id: i64,
        requested_by: String,
        requested_name: Option<String>,
        source: String,
        target_adapter: MediaTarget,
    ) -> AppResult<PlaybackItem> {
        let item = PlaybackItem {
            id: Uuid::now_v7().to_string(),
            sound_id: 0,
            music_id: Some(music_id),
            command_id: None,
            requested_by: requested_by.clone(),
            requested_name: requested_name.clone(),
            source: source.clone(),
            target_adapter,
            title: None,
        };
        let record = MediaQueueRecord {
            id: item.id.clone(),
            kind: "music".to_owned(),
            target_adapter,
            resource_id: Some(music_id.to_string()),
            provider: None,
            payload: json!({ "musicId": music_id }),
            request: MediaQueueRequestContext {
                requested_by,
                requested_name,
                source,
                command_name: None,
                command_id: None,
                channel_id: None,
                correlation_id: None,
            },
        };
        self.queue_repo()
            .add(&record, false, MAX_UNIFIED_QUEUE_SIZE)?;
        self.wake.notify_one();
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
        self.stop_flag.store(true, Ordering::SeqCst);
        self.stop_notify.notify_waiters();
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(prev) = guard.current.take() {
            guard.previous.push(prev);
        }
        guard.progress_ms = 0;
        guard.paused = false;
        drop(guard);
        self.wake.notify_one();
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
        self.set_volume_for(MediaTarget::TeamSpeak, volume)
    }

    pub fn set_volume_for(&self, target: MediaTarget, volume: u8) -> u8 {
        let clamped = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.sound_volumes.set(target, volume)
        };
        let _ = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO adapter_volumes (media_kind, target_adapter, volume, updated_at) \
                 VALUES ('sound', ?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
                 ON CONFLICT(media_kind, target_adapter) DO UPDATE SET \
                   volume = excluded.volume, \
                   updated_at = excluded.updated_at",
                params![target.as_str(), i64::from(clamped)],
            )?;
            Ok(())
        });
        clamped
    }

    pub fn set_music_volume(&self, volume: u8) -> u8 {
        self.set_music_volume_for(MediaTarget::TeamSpeak, volume)
    }

    pub fn set_music_volume_for(&self, target: MediaTarget, volume: u8) -> u8 {
        let clamped = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.music_volumes.set(target, volume)
        };
        let _ = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO adapter_volumes (media_kind, target_adapter, volume, updated_at) \
                 VALUES ('music', ?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
                 ON CONFLICT(media_kind, target_adapter) DO UPDATE SET \
                   volume = excluded.volume, \
                   updated_at = excluded.updated_at",
                params![target.as_str(), i64::from(clamped)],
            )?;
            Ok(())
        });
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

    /// Spawns the background audio playback worker that automatically consumes queued
    /// soundboard sounds and music tracks and fans out 20ms Opus frames to all active adapters.
    pub fn spawn_worker(state: AppState) {
        tokio::spawn(async move {
            loop {
                let next = match state.playback.queue_repo().take_next_audio() {
                    Ok(item) => item,
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to pop next audio queue item");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                };

                let Some(record) = next else {
                    tokio::select! {
                        () = state.playback.wake.notified() => {}
                        () = tokio::time::sleep(Duration::from_secs(2)) => {}
                    }
                    continue;
                };

                play_queue_record(&state, record).await;
            }
        });
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedAudio {
    pub item: PlaybackItem,
    pub input_source: String,
    pub duration_ms: u64,
    pub volume_gain: f64,
    pub is_music: bool,
    pub target_adapter: MediaTarget,
}

/// Computes the linear `FFmpeg` volume gain (`0.0..=1.0`) for a soundboard sound
/// by combining the global soundboard volume (`0..=100`) and the individual
/// sound's configured volume (`0..=100`).
#[must_use]
pub fn effective_sound_gain(global_volume: u8, sound_volume: i64) -> f64 {
    let global = f64::from(global_volume.min(100)) / 100.0;
    let sound = f64::from(u8::try_from(sound_volume.clamp(0, 100)).unwrap_or(0)) / 100.0;
    global * sound
}

/// Builds the `FFmpeg` arguments used to transcode audio into 20ms Ogg/Opus frames
/// with the requested linear volume gain (`0.0..=1.0`).
#[must_use]
pub fn build_ffmpeg_opus_args(ffmpeg_input: &str, threads: usize, vol_gain: f64) -> Vec<String> {
    let clamped_gain = vol_gain.clamp(0.0, 1.0);
    vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        ffmpeg_input.to_owned(),
        "-threads".to_owned(),
        threads.clamp(1, 2).to_string(),
        "-vn".to_owned(),
        "-ar".to_owned(),
        "48000".to_owned(),
        "-ac".to_owned(),
        "2".to_owned(),
        "-af".to_owned(),
        format!("volume={clamped_gain:.3}"),
        "-c:a".to_owned(),
        "libopus".to_owned(),
        "-b:a".to_owned(),
        "96k".to_owned(),
        "-frame_duration".to_owned(),
        "20".to_owned(),
        "-application".to_owned(),
        "audio".to_owned(),
        "-vbr".to_owned(),
        "off".to_owned(),
        "-f".to_owned(),
        "ogg".to_owned(),
        "pipe:1".to_owned(),
    ]
}

#[allow(clippy::too_many_lines)]
async fn play_queue_record(state: &AppState, record: MediaQueueRecord) {
    let resolved = match resolve_record(state, &record) {
        Ok(r) => r,
        Err(err) => {
            tracing::warn!(error = %err, kind = %record.kind, id = %record.id, "failed to resolve audio item");
            state.broadcast("playback.error", json!({ "error": err.to_string() }));
            state.broadcast("queue.updated", json!({}));
            return;
        }
    };

    state.playback.stop_flag.store(false, Ordering::SeqCst);
    {
        let mut guard = state
            .playback
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.current = Some(resolved.item.clone());
        guard.progress_ms = 0;
        guard.paused = false;
    }

    state.broadcast(
        "playback.started",
        json!({
            "item": resolved.item,
            "durationMs": resolved.duration_ms,
        }),
    );
    let now_playing_meta = build_audio_now_playing_meta(state, &resolved);
    let now_playing_started = state.now_playing.start_audio_session(now_playing_meta);
    state.broadcast("now_playing.started", json!(now_playing_started));
    state.broadcast("queue.updated", json!({}));
    state.prefetch.sync(state);

    let result = stream_opus_audio(state, &resolved).await;
    let was_stopped = state.playback.stop_flag.swap(false, Ordering::SeqCst);

    let repeat_mode = {
        let mut guard = state
            .playback
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(finished) = guard.current.take() {
            guard.previous.push(finished);
        }
        guard.progress_ms = 0;
        guard.paused = false;
        guard.repeat
    };

    let (status_str, err_msg) = match result {
        Ok(()) if was_stopped => ("stopped", None),
        Ok(()) => ("completed", None),
        Err(ref err) => {
            tracing::warn!(error = %err, "audio playback failed");
            ("error", Some(err.to_string()))
        }
    };

    record_audio_history(state, &resolved, status_str, err_msg.as_deref());

    if let Some(ref err_text) = err_msg {
        state.broadcast("playback.error", json!({ "error": err_text }));
    }

    let now_playing_ended = state.now_playing.end_audio_session(err_msg.clone());
    if let Some(ref err_text) = err_msg {
        state.broadcast(
            "now_playing.error",
            json!({
                "error": err_text,
                "snapshot": now_playing_ended,
            }),
        );
    }
    state.broadcast("now_playing.ended", json!(now_playing_ended));

    if !was_stopped && err_msg.is_none() {
        match repeat_mode {
            RepeatMode::One => {
                let _ = state
                    .playback
                    .queue_repo()
                    .add(&record, true, MAX_UNIFIED_QUEUE_SIZE);
            }
            RepeatMode::All => {
                let mut requeued = record;
                requeued.id = Uuid::new_v4().to_string();
                let _ = state
                    .playback
                    .queue_repo()
                    .add(&requeued, false, MAX_UNIFIED_QUEUE_SIZE);
            }
            RepeatMode::Off => {}
        }
    }

    state.broadcast(
        if was_stopped {
            "playback.stopped"
        } else {
            "playback.ended"
        },
        json!({ "item": resolved.item }),
    );
    state.broadcast("queue.updated", json!({}));
}

pub fn resolve_record(state: &AppState, record: &MediaQueueRecord) -> AppResult<ResolvedAudio> {
    if record.kind == "sound" {
        let sound_id = record
            .payload
            .get("soundId")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| AppError::bad_request("soundId ausente na fila"))?;
        let repo = SoundboardRepository::new(state.db.clone());
        let sound = repo
            .get_sound(sound_id)?
            .ok_or_else(|| AppError::not_found("Som não encontrado"))?;
        let path = state.env.storage.sounds_dir.join(&sound.stored_filename);
        assert_scoped_path(&state.env.storage.sounds_dir, &path)?;
        let global_vol = state.playback.sound_volume_for(record.target_adapter);
        let effective_sound_vol = repo
            .get_sound_volume_for(sound.id, record.target_adapter)?
            .unwrap_or(sound.volume);
        let volume_gain = effective_sound_gain(global_vol, effective_sound_vol);
        tracing::info!(
            sound_id = sound.id,
            sound_name = %sound.name,
            target = %record.target_adapter,
            sound_volume = effective_sound_vol,
            global_volume = global_vol,
            effective_gain = volume_gain,
            "resolved soundboard item volume for audio playback"
        );
        return Ok(ResolvedAudio {
            item: PlaybackItem {
                id: record.id.clone(),
                sound_id: sound.id,
                music_id: None,
                command_id: record.request.command_id,
                requested_by: record.request.requested_by.clone(),
                requested_name: record.request.requested_name.clone(),
                source: record.request.source.clone(),
                target_adapter: record.target_adapter,
                title: Some(sound.name),
            },
            input_source: path.to_string_lossy().into_owned(),
            duration_ms: u64::try_from(sound.duration_ms.unwrap_or(0).max(0)).unwrap_or(0),
            volume_gain,
            is_music: false,
            target_adapter: record.target_adapter,
        });
    }

    let music_id = record
        .payload
        .get("musicId")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| AppError::bad_request("musicId ausente na fila"))?;
    let repo = MusicRepository::new(state.db.clone());
    let track = repo
        .get_track(music_id)?
        .ok_or_else(|| AppError::not_found("Faixa de música não encontrada"))?;
    let vol = state.playback.music_volume_for(record.target_adapter);
    let volume_gain = f64::from(vol.min(100)) / 100.0;
    Ok(ResolvedAudio {
        item: PlaybackItem {
            id: record.id.clone(),
            sound_id: 0,
            music_id: Some(track.id),
            command_id: None,
            requested_by: record.request.requested_by.clone(),
            requested_name: record.request.requested_name.clone(),
            source: record.request.source.clone(),
            target_adapter: record.target_adapter,
            title: Some(track.title),
        },
        input_source: track.url,
        duration_ms: u64::try_from(track.duration_ms.unwrap_or(0).max(0)).unwrap_or(0),
        volume_gain,
        is_music: true,
        target_adapter: record.target_adapter,
    })
}

mod streaming;
use streaming::stream_opus_audio;

fn record_audio_history(
    state: &AppState,
    audio: &ResolvedAudio,
    status: &str,
    error: Option<&str>,
) {
    let history_repo =
        crate::infrastructure::repositories::history::HistoryRepository::new(state.db.clone());
    let parsed_status = status
        .parse::<crate::domain::history::HistoryStatus>()
        .unwrap_or(crate::domain::history::HistoryStatus::Completed);
    let source = crate::domain::history::HistorySource::from_str_lossy(&audio.item.source);
    let channel_id = state.teamspeak.status().channel_id;

    if audio.is_music {
        if let Some(track_id) = audio.item.music_id {
            let track = MusicRepository::new(state.db.clone())
                .get_track(track_id)
                .ok()
                .flatten();
            let title = track
                .as_ref()
                .map(|t| t.title.clone())
                .or_else(|| audio.item.title.clone())
                .unwrap_or_else(|| "Música removida".to_owned());
            let entry = crate::domain::history::NewHistoryEntry {
                category: crate::domain::history::HistoryCategory::Music,
                action: "music.play".to_owned(),
                status: parsed_status,
                title,
                resource_id: Some(track_id.to_string()),
                queue_item_id: Some(audio.item.id.clone()),
                correlation_id: None,
                requested_by: audio.item.requested_by.clone(),
                requested_name: audio.item.requested_name.clone(),
                source,
                target_adapter: audio.target_adapter,
                channel_id,
                provider: track.as_ref().map(|t| t.provider.clone()),
                error_message: error.map(str::to_owned),
                metadata: crate::domain::history::HistoryMetadata::Music {
                    track_id: Some(track_id),
                    artist: track.as_ref().and_then(|t| t.artist.clone()),
                    album: track.as_ref().and_then(|t| t.album.clone()),
                    duration_ms: track.as_ref().and_then(|t| t.duration_ms),
                    source_url: track.as_ref().map(|t| t.url.clone()),
                    command_name: None,
                },
            };
            if let Err(err) = history_repo.record(&entry) {
                tracing::warn!(error = %err, "failed to record music playback history");
            }
        }
    } else if audio.item.sound_id > 0 {
        let sound_repo = SoundboardRepository::new(state.db.clone());
        let sound = sound_repo.get_sound(audio.item.sound_id).ok().flatten();
        let command_name = audio.item.command_id.and_then(|cid| {
            state
                .db
                .with_conn(|c| {
                    c.query_row(
                        "SELECT trigger FROM commands WHERE id = ?1",
                        params![cid],
                        |r| r.get::<_, String>(0),
                    )
                })
                .ok()
        });
        let sound_name = sound
            .as_ref()
            .map(|s| s.name.clone())
            .or_else(|| audio.item.title.clone());
        let title = sound_name
            .clone()
            .unwrap_or_else(|| "Som removido".to_owned());
        let entry = crate::domain::history::NewHistoryEntry {
            category: crate::domain::history::HistoryCategory::Sound,
            action: "sound.play".to_owned(),
            status: parsed_status,
            title,
            resource_id: Some(audio.item.sound_id.to_string()),
            queue_item_id: Some(audio.item.id.clone()),
            correlation_id: None,
            requested_by: audio.item.requested_by.clone(),
            requested_name: audio.item.requested_name.clone(),
            source,
            target_adapter: audio.target_adapter,
            channel_id,
            provider: Some("soundboard".to_owned()),
            error_message: error.map(str::to_owned),
            metadata: crate::domain::history::HistoryMetadata::Sound {
                sound_id: Some(audio.item.sound_id),
                sound_name,
                command_id: audio.item.command_id,
                command_name,
                duration_ms: sound.as_ref().and_then(|s| s.duration_ms),
            },
        };
        if let Err(err) = history_repo.record(&entry) {
            tracing::warn!(error = %err, "failed to record sound playback history");
        }
    }
}

fn build_audio_now_playing_meta(
    state: &AppState,
    audio: &ResolvedAudio,
) -> crate::domain::now_playing::AudioSessionMeta {
    use crate::domain::now_playing::{AudioSessionMeta, NowPlayingMediaType};

    let requested_by = audio.item.requested_name.clone().or_else(|| {
        (!audio.item.requested_by.trim().is_empty()).then(|| audio.item.requested_by.clone())
    });
    let duration_ms = (audio.duration_ms > 0).then_some(audio.duration_ms);

    if audio.is_music {
        let track = audio
            .item
            .music_id
            .and_then(|id| MusicRepository::new(state.db.clone()).get_track(id).ok())
            .flatten();
        let title = track
            .as_ref()
            .map(|t| t.title.clone())
            .or_else(|| audio.item.title.clone())
            .unwrap_or_else(|| "Música".to_owned());
        let source = track
            .as_ref()
            .map(|t| t.provider.clone())
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(|| "music".to_owned());
        AudioSessionMeta {
            media_type: NowPlayingMediaType::Music,
            title,
            artist: track.as_ref().and_then(|t| t.artist.clone()),
            album: track.as_ref().and_then(|t| t.album.clone()),
            source,
            requested_by,
            duration_ms,
        }
    } else {
        let title = audio.item.title.clone().unwrap_or_else(|| "Som".to_owned());
        AudioSessionMeta {
            media_type: NowPlayingMediaType::Sound,
            title,
            artist: None,
            album: None,
            source: "soundboard".to_owned(),
            requested_by,
            duration_ms,
        }
    }
}
