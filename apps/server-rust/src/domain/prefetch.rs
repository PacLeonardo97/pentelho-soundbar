use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::app::AppState;
use crate::domain::torrent::engine::TorrentHttpStream;
use crate::domain::video::player::VideoPlayerState;
use crate::infrastructure::music_provider::normalize_youtube_video_url;
use crate::infrastructure::repositories::music::MusicRepository;
use crate::infrastructure::repositories::queue::{MediaQueueRecord, MediaQueueRepository};
use crate::infrastructure::repositories::soundboard::SoundboardRepository;
use crate::infrastructure::repositories::video::{VideoItem, VideoRepository};
use crate::shared::security::assert_scoped_path;

/// Bounded pre-buffer channel capacity (32 * 32 KB ~= 1 MB for audio, 64 * 32 KB ~= 2 MB for video).
const AUDIO_PREBUFFER_CHUNKS: usize = 32;
const VIDEO_PREBUFFER_CHUNKS: usize = 64;
const CHUNK_SIZE_BYTES: usize = 32 * 1024;

/// A live pre-buffered `yt-dlp` byte stream ready to pipe immediately into `ffmpeg`'s `pipe:0`.
pub struct PrefetchedPipe {
    pub rx: mpsc::Receiver<Vec<u8>>,
    pub child: Child,
}

/// Ready-to-consume prefetched video media.
pub enum PrefetchedVideoMedia {
    LocalFile(String),
    YouTubePipe(PrefetchedPipe),
    TorrentStream(TorrentHttpStream),
}

/// Public snapshot of what is currently prefetched (useful for diagnostics & tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefetchStateSnapshot {
    pub item_id: String,
    pub kind: String,
    pub ready: bool,
}

enum PreparedPayload {
    SoundWarm {
        path: String,
    },
    MusicPipe(Option<PrefetchedPipe>),
    VideoMedia {
        video_key: String,
        media: Arc<tokio::sync::Mutex<Option<PrefetchedVideoMedia>>>,
        ready: Arc<AtomicBool>,
    },
}

struct PreparedEntry {
    item_id: String,
    kind: String,
    cancel: Arc<AtomicBool>,
    payload: PreparedPayload,
}

impl PreparedEntry {
    fn dispose(mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        match self.payload {
            PreparedPayload::SoundWarm { .. } => {}
            PreparedPayload::MusicPipe(Some(mut pipe)) => {
                let _ = pipe.child.start_kill();
            }
            PreparedPayload::MusicPipe(None) => {}
            PreparedPayload::VideoMedia { media, .. } => {
                tokio::spawn(async move {
                    let taken = media.lock().await.take();
                    match taken {
                        Some(PrefetchedVideoMedia::YouTubePipe(mut pipe)) => {
                            let _ = pipe.child.kill().await;
                        }
                        Some(PrefetchedVideoMedia::TorrentStream(stream)) => {
                            stream.stop_flag.store(true, Ordering::SeqCst);
                        }
                        Some(PrefetchedVideoMedia::LocalFile(_)) | None => {}
                    }
                });
            }
        }
    }
}

/// Manages background pre-fetching of ONLY the first queued item in `media_queue`
/// while another media item is actively playing, ensuring smooth transitions without
/// starving the currently active stream.
#[derive(Clone, Default)]
pub struct MediaPrefetchService {
    inner: Arc<Mutex<Option<PreparedEntry>>>,
}

impl MediaPrefetchService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> Option<PrefetchStateSnapshot> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().map(|entry| {
            let ready = match &entry.payload {
                PreparedPayload::SoundWarm { .. } | PreparedPayload::MusicPipe(Some(_)) => true,
                PreparedPayload::MusicPipe(None) => false,
                PreparedPayload::VideoMedia { ready, .. } => ready.load(Ordering::SeqCst),
            };
            PrefetchStateSnapshot {
                item_id: entry.item_id.clone(),
                kind: entry.kind.clone(),
                ready,
            }
        })
    }

    /// Cancels and disposes any active prefetch.
    pub fn clear(&self) {
        let old = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(entry) = old {
            entry.dispose();
        }
    }

    /// Synchronizes prefetch state with the current head of `media_queue`:
    /// - If nothing is currently playing -> clears prefetch.
    /// - If queue head changed -> disposes old prefetch and starts prefetching the new head.
    /// - If queue head is already prefetched -> keeps it untouched.
    pub fn sync(&self, state: &AppState) {
        let is_audio_active = state.playback.status().current.is_some();
        let is_video_active = matches!(
            state.video_player.status().state,
            VideoPlayerState::Connecting
                | VideoPlayerState::Buffering
                | VideoPlayerState::Playing
                | VideoPlayerState::Paused
        );
        if !is_audio_active && !is_video_active {
            self.clear();
            return;
        }

        let head = MediaQueueRepository::new(state.db.clone())
            .peek()
            .ok()
            .flatten();
        let Some(record) = head else {
            self.clear();
            return;
        };

        {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(ref existing) = *guard {
                if existing.item_id == record.id {
                    return;
                }
            }
            if let Some(old) = guard.take() {
                old.dispose();
            }
        }

        // In unit/integration tests, avoid spawning external yt-dlp/DHT network processes unless
        // the item is local.
        let allow_network = state.env.node_env != crate::config::env::NodeEnv::Test;
        self.start_for_record(state, &record, allow_network);
    }

    /// Claims a prefetched `yt-dlp` music pipe if it matches `item_id`.
    pub fn take_music_pipe(&self, item_id: &str) -> Option<PrefetchedPipe> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let matches = guard
            .as_ref()
            .is_some_and(|e| e.item_id == item_id && e.kind == "music");
        if !matches {
            return None;
        }
        let entry = guard.take()?;
        match entry.payload {
            PreparedPayload::MusicPipe(pipe) => pipe,
            _ => None,
        }
    }

    /// Claims a prefetched video media source if it matches `video_key` (`video.id` or canonical URL)
    /// and is already ready.
    pub async fn take_video_media(&self, video_key: &str) -> Option<PrefetchedVideoMedia> {
        let media_arc = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let matches = guard.as_ref().is_some_and(|e| {
                matches!(
                    &e.payload,
                    PreparedPayload::VideoMedia { video_key: k, .. } if k == video_key
                )
            });
            if !matches {
                return None;
            }
            let entry = guard.take()?;
            match entry.payload {
                PreparedPayload::VideoMedia { media, .. } => media,
                _ => return None,
            }
        };
        media_arc.lock().await.take()
    }

    fn start_for_record(&self, state: &AppState, record: &MediaQueueRecord, allow_network: bool) {
        match record.kind.as_str() {
            "sound" => self.start_sound_prefetch(state, record),
            "music" => {
                if allow_network {
                    self.start_music_prefetch(state, record);
                }
            }
            "video" => self.start_video_prefetch(state, record, allow_network),
            _ => {}
        }
    }

    fn start_sound_prefetch(&self, state: &AppState, record: &MediaQueueRecord) {
        let Some(sound_id) = record
            .payload
            .get("soundId")
            .and_then(serde_json::Value::as_i64)
        else {
            return;
        };
        let Ok(Some(sound)) = SoundboardRepository::new(state.db.clone()).get_sound(sound_id)
        else {
            return;
        };
        let path = state.env.storage.sounds_dir.join(&sound.stored_filename);
        if assert_scoped_path(&state.env.storage.sounds_dir, &path).is_err() {
            return;
        }
        let path_str = path.to_string_lossy().into_owned();
        let cancel = Arc::new(AtomicBool::new(false));
        let warm_path = path.clone();
        tokio::spawn(async move {
            if let Ok(mut file) = tokio::fs::File::open(warm_path).await {
                let mut buf = vec![0u8; 64 * 1024];
                let _ = file.read(&mut buf).await;
            }
        });
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(PreparedEntry {
            item_id: record.id.clone(),
            kind: "sound".to_owned(),
            cancel,
            payload: PreparedPayload::SoundWarm { path: path_str },
        });
    }

    fn start_music_prefetch(&self, state: &AppState, record: &MediaQueueRecord) {
        let Some(music_id) = record
            .payload
            .get("musicId")
            .and_then(serde_json::Value::as_i64)
        else {
            return;
        };
        let Ok(Some(track)) = MusicRepository::new(state.db.clone()).get_track(music_id) else {
            return;
        };
        if !track.url.starts_with("http://") && !track.url.starts_with("https://") {
            return;
        }
        let Some(pipe) = spawn_ytdlp_prebuffer(&track.url, "bestaudio/best", AUDIO_PREBUFFER_CHUNKS)
        else {
            return;
        };
        tracing::info!(
            item_id = %record.id,
            title = %track.title,
            "pre-fetching next music track in background"
        );
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(PreparedEntry {
            item_id: record.id.clone(),
            kind: "music".to_owned(),
            cancel: Arc::new(AtomicBool::new(false)),
            payload: PreparedPayload::MusicPipe(Some(pipe)),
        });
    }

    fn start_video_prefetch(
        &self,
        state: &AppState,
        record: &MediaQueueRecord,
        allow_network: bool,
    ) {
        let Ok(video) = serde_json::from_value::<VideoItem>(record.payload.clone()) else {
            return;
        };
        let video_key = video_prefetch_key(&video);
        let cancel = Arc::new(AtomicBool::new(false));
        let media = Arc::new(tokio::sync::Mutex::new(None));
        let ready = Arc::new(AtomicBool::new(false));

        match video.provider.as_str() {
            "local" => {
                let Ok(Some(stored)) = VideoRepository::new(state.db.clone()).get(&video.id) else {
                    return;
                };
                let path = state.env.storage.videos_dir.join(&stored.stored_filename);
                if assert_scoped_path(&state.env.storage.videos_dir, &path).is_err() {
                    return;
                }
                let path_str = path.to_string_lossy().into_owned();
                let media_bg = Arc::clone(&media);
                let ready_bg = Arc::clone(&ready);
                tokio::spawn(async move {
                    if let Ok(mut f) = tokio::fs::File::open(&path).await {
                        let mut buf = vec![0u8; 256 * 1024];
                        let _ = f.read(&mut buf).await;
                    }
                    *media_bg.lock().await = Some(PrefetchedVideoMedia::LocalFile(path_str));
                    ready_bg.store(true, Ordering::SeqCst);
                });
            }
            "youtube" => {
                if !allow_network {
                    return;
                }
                let Some(url) = video.source_url.as_deref() else {
                    return;
                };
                let Ok((_id, canonical)) = normalize_youtube_video_url(url) else {
                    return;
                };
                let Some(pipe) = spawn_ytdlp_prebuffer(
                    &canonical,
                    "best[height<=720]/best",
                    VIDEO_PREBUFFER_CHUNKS,
                ) else {
                    return;
                };
                tracing::info!(
                    item_id = %record.id,
                    title = %video.title,
                    "pre-fetching next YouTube video in background"
                );
                let media_bg = Arc::clone(&media);
                let ready_bg = Arc::clone(&ready);
                tokio::spawn(async move {
                    *media_bg.lock().await = Some(PrefetchedVideoMedia::YouTubePipe(pipe));
                    ready_bg.store(true, Ordering::SeqCst);
                });
            }
            "torrent" => {
                if !allow_network {
                    return;
                }
                let state_bg = state.clone();
                let video_id = video.id.clone();
                let fallback_magnet = video.source_url.clone();
                let title = video.title.clone();
                let cancel_bg = Arc::clone(&cancel);
                let media_bg = Arc::clone(&media);
                let ready_bg = Arc::clone(&ready);
                tokio::spawn(async move {
                    let source = state_bg.torrent.get_source(&video_id).ok().flatten();
                    let Some(magnet) = source
                        .as_ref()
                        .map(|s| s.magnet.clone())
                        .or(fallback_magnet)
                    else {
                        return;
                    };
                    let file_idx = source
                        .as_ref()
                        .and_then(|s| usize::try_from(s.file_index).ok());
                    tracing::info!(%video_id, %title, "pre-fetching next torrent video in background");
                    match state_bg.torrent.open_http_stream(&magnet, file_idx).await {
                        Ok(stream) => {
                            if cancel_bg.load(Ordering::SeqCst) {
                                stream.stop_flag.store(true, Ordering::SeqCst);
                                return;
                            }
                            *media_bg.lock().await = Some(PrefetchedVideoMedia::TorrentStream(stream));
                            ready_bg.store(true, Ordering::SeqCst);
                        }
                        Err(err) => {
                            tracing::debug!(error = %err, %video_id, "torrent prefetch failed (will retry on play)");
                        }
                    }
                });
            }
            _ => return,
        }

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(PreparedEntry {
            item_id: record.id.clone(),
            kind: "video".to_owned(),
            cancel,
            payload: PreparedPayload::VideoMedia {
                video_key,
                media,
                ready,
            },
        });
    }
}

pub fn video_prefetch_key(video: &VideoItem) -> String {
    if video.provider == "youtube" {
        video
            .source_url
            .clone()
            .unwrap_or_else(|| video.id.clone())
    } else {
        video.id.clone()
    }
}

fn spawn_ytdlp_prebuffer(url: &str, format: &str, max_chunks: usize) -> Option<PrefetchedPipe> {
    let mut child = Command::new("yt-dlp")
        .args([
            "--no-playlist",
            "--no-warnings",
            "--quiet",
            "-f",
            format,
            "-o",
            "-",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;

    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>(max_chunks);
    tokio::spawn(async move {
        let mut buf = vec![0u8; CHUNK_SIZE_BYTES];
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    Some(PrefetchedPipe { rx, child })
}
