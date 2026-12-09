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
use crate::domain::audio::ogg_opus::OggOpusReader;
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
    wake: Arc<Notify>,
    stop_flag: Arc<AtomicBool>,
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
            wake: Arc::new(Notify::new()),
            stop_flag: Arc::new(AtomicBool::new(false)),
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
            id: Uuid::now_v7().to_string(),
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
        let item = PlaybackItem {
            id: Uuid::now_v7().to_string(),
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

    /// Spawns the background audio playback worker that automatically consumes queued
    /// soundboard sounds and music tracks and streams 20ms Opus frames to `TeamSpeak`.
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
    state.broadcast("queue.updated", json!({}));
    state.prefetch.sync(state);

    let result = stream_opus_to_teamspeak(state, &resolved).await;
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
        let global_vol = state.playback.status().volume;
        let volume_gain = effective_sound_gain(global_vol, sound.volume);
        tracing::info!(
            sound_id = sound.id,
            sound_name = %sound.name,
            sound_volume = sound.volume,
            global_volume = global_vol,
            effective_gain = volume_gain,
            "resolved soundboard item volume for TeamSpeak playback"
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
                title: Some(sound.name),
            },
            input_source: path.to_string_lossy().into_owned(),
            duration_ms: u64::try_from(sound.duration_ms.unwrap_or(0).max(0)).unwrap_or(0),
            volume_gain,
            is_music: false,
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
    let vol = state.playback.status().music_volume;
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
            title: Some(track.title),
        },
        input_source: track.url,
        duration_ms: u64::try_from(track.duration_ms.unwrap_or(0).max(0)).unwrap_or(0),
        volume_gain,
        is_music: true,
    })
}

#[allow(clippy::too_many_lines)]
async fn stream_opus_to_teamspeak(state: &AppState, audio: &ResolvedAudio) -> AppResult<()> {
    if !state.teamspeak.status().connected {
        return Err(AppError::conflict(
            "Bot desconectado do TeamSpeak para reproduzir áudio",
        ));
    }

    let vol_gain = audio.volume_gain;
    let use_ytdlp_pipe = audio.is_music
        && (audio.input_source.starts_with("http://")
            || audio.input_source.starts_with("https://"));

    let prefetched_pipe = if use_ytdlp_pipe {
        state.prefetch.take_music_pipe(&audio.item.id)
    } else {
        None
    };

    let (mut ytdlp_child, mut prefetched_rx) = if let Some(pipe) = prefetched_pipe {
        tracing::info!(item_id = %audio.item.id, "using pre-buffered music pipe for instant start");
        (Some(pipe.child), Some(pipe.rx))
    } else if use_ytdlp_pipe {
        let child = Command::new("yt-dlp")
            .args([
                "--no-playlist",
                "--no-warnings",
                "--quiet",
                "-f",
                "bestaudio/best",
                "-o",
                "-",
                &audio.input_source,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    AppError::service_unavailable("yt-dlp não encontrado no servidor")
                } else {
                    AppError::service_unavailable(format!("Falha ao iniciar yt-dlp: {err}"))
                }
            })?;
        (Some(child), None)
    } else {
        (None, None)
    };

    let ffmpeg_input = if use_ytdlp_pipe {
        "pipe:0".to_owned()
    } else {
        audio.input_source.clone()
    };

    if matches!(
        state.capabilities.status("media.encoding.libopus"),
        Some(crate::infrastructure::hardware::capabilities::CapabilityStatus::Unavailable)
    ) {
        if let Some(ref mut yt) = ytdlp_child {
            let _ = yt.kill().await;
            let _ = yt.wait().await;
        }
        return Err(AppError::service_unavailable(
            "Encoder Opus indisponível no snapshot de capacidades; atualize as capacidades após corrigir o FFmpeg",
        ));
    }
    let threads = state
        .capabilities
        .get::<usize>("cpu.available_threads")?
        .unwrap_or(2);

    let (mut child, mut decoder_child, pcm_credits) = if audio.is_music {
        // Real-time low-latency volume pipeline for music:
        // yt-dlp/file -> ffmpeg (PCM s16le 48kHz stereo) -> backpressured 20ms Rust PCM gain
        // -> ffmpeg (libopus Ogg with 20ms page_duration + flush_packets) -> TeamSpeak.
        // Backpressure via `Semaphore(10)` caps pre-scaled audio to ~200ms total, giving
        // libopus/Ogg enough frames to emit headers immediately while keeping slider
        // changes in TeamSpeak near-instant (~100-200ms).
        let credits = Arc::new(tokio::sync::Semaphore::new(10));
        let mut dec_cmd = Command::new("ffmpeg");
        dec_cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                &threads.to_string(),
                "-i",
                &ffmpeg_input,
                "-vn",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdin(if use_ytdlp_pipe {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut dec = dec_cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                AppError::service_unavailable("ffmpeg não encontrado no servidor")
            } else {
                AppError::service_unavailable(format!("Falha ao iniciar decoder ffmpeg: {err}"))
            }
        })?;

        if let Some(mut rx) = prefetched_rx.take()
            && let Some(mut dec_in) = dec.stdin.take()
        {
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                while let Some(chunk) = rx.recv().await {
                    if dec_in.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
            });
        } else if let Some(ref mut yt) = ytdlp_child
            && let (Some(mut yt_out), Some(mut dec_in)) = (yt.stdout.take(), dec.stdin.take())
        {
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut yt_out, &mut dec_in).await;
            });
        }

        let mut enc_cmd = Command::new("ffmpeg");
        enc_cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                &threads.to_string(),
                "-probesize",
                "32",
                "-analyzeduration",
                "0",
                "-f",
                "s16le",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-i",
                "pipe:0",
                "-c:a",
                "libopus",
                "-b:a",
                "64k",
                "-vbr",
                "on",
                "-application",
                "audio",
                "-frame_duration",
                "20",
                "-flush_packets",
                "1",
                "-page_duration",
                "20000",
                "-f",
                "ogg",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut enc = enc_cmd.spawn().map_err(|err| {
            AppError::service_unavailable(format!("Falha ao iniciar encoder Opus ffmpeg: {err}"))
        })?;

        if let (Some(mut dec_out), Some(mut enc_in)) = (dec.stdout.take(), enc.stdin.take()) {
            let playback_for_gain = state.playback.clone();
            let credits_for_pcm = credits.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                // 20ms at 48kHz stereo s16le = 960 * 2 * 2 = 3840 bytes.
                let mut frame_buf = [0u8; 3840];
                loop {
                    let Ok(permit) = credits_for_pcm.acquire().await else {
                        break;
                    };
                    permit.forget();

                    let mut filled = 0usize;
                    let mut eof = false;
                    while filled < frame_buf.len() {
                        match dec_out.read(&mut frame_buf[filled..]).await {
                            Ok(0) | Err(_) => {
                                eof = true;
                                break;
                            }
                            Ok(n) => filled += n,
                        }
                    }
                    let even_n = filled & !1;
                    if even_n > 0 {
                        let vol = playback_for_gain.status().music_volume;
                        let scaled =
                            crate::domain::audio::pcm::apply_pcm_volume(&frame_buf[..even_n], vol);
                        if enc_in.write_all(&scaled).await.is_err() {
                            break;
                        }
                        let _ = enc_in.flush().await;
                    }
                    if eof {
                        break;
                    }
                }
            });
        }

        (enc, Some(dec), Some(credits))
    } else {
        let args = build_ffmpeg_opus_args(&ffmpeg_input, threads, vol_gain);
        let mut cmd = Command::new("ffmpeg");
        cmd.args(&args)
            .stdin(if use_ytdlp_pipe {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut single = cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                AppError::service_unavailable("ffmpeg não encontrado no servidor")
            } else {
                AppError::service_unavailable(format!("Falha ao iniciar ffmpeg: {err}"))
            }
        })?;

        if let Some(mut rx) = prefetched_rx.take()
            && let Some(mut ff_in) = single.stdin.take()
        {
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                while let Some(chunk) = rx.recv().await {
                    if ff_in.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
            });
        } else if let Some(ref mut yt) = ytdlp_child
            && let (Some(mut yt_out), Some(mut ff_in)) = (yt.stdout.take(), single.stdin.take())
        {
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut yt_out, &mut ff_in).await;
            });
        }

        (single, None, None)
    };

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::internal("stdout do ffmpeg indisponível"))?;
    let mut stderr_pipe = child.stderr.take();
    let mut reader = if audio.is_music {
        OggOpusReader::with_timeout(stdout, Duration::from_secs(30))
    } else {
        OggOpusReader::new(stdout)
    }
    .map_err(|err| {
        AppError::service_unavailable(format!("Falha ao inicializar leitor Ogg/Opus: {err}"))
    })?;
    let is_dev = state.env.node_env == crate::config::env::NodeEnv::Development;
    if is_dev {
        tracing::info!(
            item_id = %audio.item.id,
            title = ?audio.item.title,
            is_music = audio.is_music,
            use_ytdlp_pipe,
            music_volume = state.playback.status().music_volume,
            "[DEV][AUDIO] iniciando pipeline Opus para TeamSpeak"
        );
    }
    let mut clock = AudioFrameClock::new();
    let mut elapsed_ms = 0u64;
    let mut frames_sent = 0u64;
    let mut last_broadcast = Instant::now();

    loop {
        if state.playback.stop_flag.load(Ordering::SeqCst) {
            if let Some(ref credits) = pcm_credits {
                credits.close();
            }
            let _ = child.kill().await;
            if let Some(ref mut dec) = decoder_child {
                let _ = dec.kill().await;
            }
            if let Some(ref mut yt) = ytdlp_child {
                let _ = yt.kill().await;
            }
            break;
        }

        if state.playback.status().paused {
            tokio::time::sleep(Duration::from_millis(20)).await;
            clock.reset();
            continue;
        }

        let Some(frame) = (match reader.next_packet().await {
            Ok(pkt) => pkt,
            Err(io_err) => {
                if let Some(ref credits) = pcm_credits {
                    credits.close();
                }
                let _ = child.kill().await;
                if let Some(ref mut dec) = decoder_child {
                    let _ = dec.kill().await;
                }
                if let Some(ref mut yt) = ytdlp_child {
                    let _ = yt.kill().await;
                }
                let mut err_buf = String::new();
                if let Some(ref mut stderr) = stderr_pipe {
                    use tokio::io::AsyncReadExt;
                    let _ = stderr.read_to_string(&mut err_buf).await;
                }
                let detail = err_buf.trim();
                if is_dev {
                    tracing::warn!(
                        item_id = %audio.item.id,
                        frames_sent,
                        io_error = %io_err,
                        ffmpeg_stderr = detail,
                        "[DEV][AUDIO] falha ao ler pacote Ogg/Opus do pipeline"
                    );
                }
                return Err(AppError::service_unavailable(if detail.is_empty() {
                    format!("Falha no streaming de áudio ({io_err})")
                } else {
                    format!("Falha no streaming de áudio ({io_err}): {detail}")
                }));
            }
        }) else {
            break;
        };

        clock.wait().await;

        if state.playback.stop_flag.load(Ordering::SeqCst) {
            if let Some(ref credits) = pcm_credits {
                credits.close();
            }
            let _ = child.kill().await;
            if let Some(ref mut dec) = decoder_child {
                let _ = dec.kill().await;
            }
            if let Some(ref mut yt) = ytdlp_child {
                let _ = yt.kill().await;
            }
            break;
        }

        if let Err(err) = state.teamspeak.send_voice_opus(frame).await {
            if let Some(ref credits) = pcm_credits {
                credits.close();
            }
            let _ = child.kill().await;
            if let Some(ref mut dec) = decoder_child {
                let _ = dec.kill().await;
            }
            if let Some(ref mut yt) = ytdlp_child {
                let _ = yt.kill().await;
            }
            return Err(err);
        }

        if let Some(ref credits) = pcm_credits {
            credits.add_permits(1);
        }

        frames_sent = frames_sent.saturating_add(1);
        elapsed_ms = elapsed_ms.saturating_add(20);
        {
            let mut guard = state
                .playback
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.progress_ms = elapsed_ms;
        }

        if last_broadcast.elapsed() >= Duration::from_millis(250) {
            state.broadcast(
                "playback.progress",
                json!({
                    "progressMs": elapsed_ms,
                    "durationMs": audio.duration_ms,
                }),
            );
            last_broadcast = Instant::now();
        }
    }

    if let Some(ref credits) = pcm_credits {
        credits.close();
    }
    let exit_status = child.wait().await;
    if let Some(ref mut dec) = decoder_child {
        let _ = dec.kill().await;
        let _ = dec.wait().await;
    }
    if let Some(ref mut yt) = ytdlp_child {
        let _ = yt.kill().await;
        let _ = yt.wait().await;
    }
    if frames_sent == 0 && !state.playback.stop_flag.load(Ordering::SeqCst) {
        let mut err_buf = String::new();
        if let Some(ref mut stderr) = stderr_pipe {
            use tokio::io::AsyncReadExt;
            let _ = stderr.read_to_string(&mut err_buf).await;
        }
        let detail = err_buf.trim();
        tracing::warn!(
            ?exit_status,
            stderr = detail,
            is_music = audio.is_music,
            "ffmpeg produced 0 Opus frames"
        );
        return Err(AppError::service_unavailable(if detail.is_empty() {
            "Falha ao decodificar áudio com ffmpeg".to_owned()
        } else {
            format!("Falha no ffmpeg: {detail}")
        }));
    }
    Ok(())
}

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
