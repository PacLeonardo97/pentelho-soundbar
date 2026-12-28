//! Real-time browser "Now Playing" state and live audio/video fan-out.
//!
//! Architectural design:
//! - Audio (`music` and `sound`): taps the exact 20 ms 48 kHz stereo Opus frames already
//!   produced for `TeamSpeak` via a non-blocking bounded `broadcast` channel (zero duplicate
//!   downloads, zero duplicate decoding/encoding, zero new `FFmpeg` processes). Each browser
//!   listener wraps the live Opus frames in lightweight RFC 7845 / RFC 3533 Ogg/Opus pages
//!   (`audio/ogg; codecs=opus`), playable natively by `HTMLAudioElement` with browser-local
//!   volume/mute controls.
//! - Video (`video`): reuses the existing `StreamForge` `WebRtcPublisher` (VP8 + Opus) with
//!   an isolated browser viewer ID namespace (`1 << 62`), preventing any collision with
//!   `TeamSpeak` client IDs.
//! - Isolation: `publish_opus_frame` is a fast no-op when zero browser listeners are connected
//!   and never blocks `TeamSpeak` delivery; slow browser listeners drop lagged frames via
//!   `RecvError::Lagged` and stay real-time.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::domain::history::MediaTarget;

/// Maximum simultaneous HTTP Ogg/Opus browser listeners to bound Raspberry Pi 5 memory/bandwidth.
pub const MAX_BROWSER_AUDIO_LISTENERS: usize = 16;

/// Bounded live audio broadcast buffer (~5.12 seconds of 20 ms Opus frames).
const LIVE_AUDIO_BROADCAST_CAPACITY: usize = 256;

/// High-bit namespace separating browser WebRTC viewer IDs from `TeamSpeak` `u16` client IDs.
const BROWSER_VIEWER_ID_BASE: u64 = 1u64 << 62;

/// Opus pre-skip samples (standard 48 kHz libopus default: 6.5 ms = 312 samples).
const OPUS_PRE_SKIP: u16 = 312;

/// Samples per 20 ms Opus frame at 48 kHz.
const OPUS_FRAME_SAMPLES_20MS: u64 = 960;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NowPlayingMediaType {
    Music,
    Sound,
    Video,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NowPlayingState {
    Idle,
    Connecting,
    Buffering,
    Playing,
    Paused,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NowPlayingTransport {
    #[serde(rename_all = "camelCase")]
    HttpOggOpus {
        stream_url: String,
        mime_type: String,
        audio_codec: String,
        sample_rate_hz: u32,
        channels: u8,
    },
    #[serde(rename_all = "camelCase")]
    WebRtc {
        audio_codec: String,
        video_codec: String,
        offer_url: String,
        answer_url: String,
        ice_url: String,
        disconnect_url_template: String,
    },
    #[serde(rename_all = "camelCase")]
    HttpWebm {
        stream_url: String,
        mime_type: String,
        audio_codec: String,
        video_codec: String,
    },
}

/// Sanitized snapshot of the media currently played by the bot for browser consumption.
/// Never exposes private URLs, credentials, filesystem paths, or bot volume controls.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingSnapshot {
    pub active: bool,
    pub session_id: Option<String>,
    pub media_type: Option<NowPlayingMediaType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<MediaTarget>,
    pub state: NowPlayingState,
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    pub source: Option<String>,
    pub requested_by: Option<String>,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub has_video: bool,
    pub listeners: usize,
    pub transport: Option<NowPlayingTransport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started_at: Option<String>,
    pub updated_at: String,
}

impl NowPlayingSnapshot {
    #[must_use]
    pub fn idle() -> Self {
        Self {
            active: false,
            session_id: None,
            media_type: None,
            target: None,
            state: NowPlayingState::Idle,
            title: None,
            artist: None,
            album: None,
            source: None,
            requested_by: None,
            position_ms: None,
            duration_ms: None,
            has_video: false,
            listeners: 0,
            transport: None,
            error: None,
            started_at: None,
            updated_at: Utc::now().to_rfc3339(),
        }
    }
}

/// Metadata supplied when starting a new audio (`music` or `sound`) browser session.
#[derive(Debug, Clone)]
pub struct AudioSessionMeta {
    pub media_type: NowPlayingMediaType,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub source: String,
    pub requested_by: Option<String>,
    pub duration_ms: Option<u64>,
}

/// Metadata supplied when starting a new video browser session.
#[derive(Debug, Clone)]
pub struct VideoSessionMeta {
    pub title: String,
    pub source: String,
    pub target: Option<MediaTarget>,
    pub requested_by: Option<String>,
    pub duration_ms: Option<u64>,
    pub state: NowPlayingState,
    pub transport_ready: bool,
}

#[derive(Debug, Clone)]
pub enum LiveAudioChunk {
    OpusFrame {
        session_id: Arc<str>,
        data: Arc<[u8]>,
    },
    EndOfSession {
        session_id: Arc<str>,
    },
}

/// RAII guard tracking an active browser HTTP Ogg/Opus listener.
/// Decrements the listener counter automatically on disconnect, cancellation, or error.
pub struct AudioListenerGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for AudioListenerGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

struct NowPlayingInner {
    snapshot: NowPlayingSnapshot,
    active_audio_session_id: Option<Arc<str>>,
    video_viewers: usize,
}

#[derive(Clone)]
pub struct NowPlayingService {
    inner: Arc<RwLock<NowPlayingInner>>,
    audio_tx: broadcast::Sender<LiveAudioChunk>,
    audio_listeners: Arc<AtomicUsize>,
    next_viewer_seq: Arc<AtomicU64>,
}

impl Default for NowPlayingService {
    fn default() -> Self {
        Self::new()
    }
}

impl NowPlayingService {
    #[must_use]
    pub fn new() -> Self {
        let (audio_tx, _) = broadcast::channel(LIVE_AUDIO_BROADCAST_CAPACITY);
        Self {
            inner: Arc::new(RwLock::new(NowPlayingInner {
                snapshot: NowPlayingSnapshot::idle(),
                active_audio_session_id: None,
                video_viewers: 0,
            })),
            audio_tx,
            audio_listeners: Arc::new(AtomicUsize::new(0)),
            next_viewer_seq: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Returns the current sanitized snapshot, reflecting live listener/viewer counts.
    #[must_use]
    pub fn snapshot(&self) -> NowPlayingSnapshot {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut snap = guard.snapshot.clone();
        snap.listeners = match snap.media_type {
            Some(NowPlayingMediaType::Video) => guard.video_viewers,
            Some(NowPlayingMediaType::Music | NowPlayingMediaType::Sound) => {
                self.audio_listeners.load(Ordering::Relaxed)
            }
            None => 0,
        };
        snap
    }

    #[must_use]
    pub fn audio_listener_count(&self) -> usize {
        self.audio_listeners.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn next_browser_viewer_id(&self) -> u64 {
        let seq = self.next_viewer_seq.fetch_add(1, Ordering::Relaxed);
        BROWSER_VIEWER_ID_BASE | seq
    }

    /// Starts a new audio (`music` or `sound`) session, closing any previous audio stream cleanly.
    pub fn start_audio_session(&self, meta: AudioSessionMeta) -> NowPlayingSnapshot {
        let session_id = Uuid::new_v4().to_string();
        let session_arc: Arc<str> = Arc::from(session_id.as_str());
        let now = Utc::now().to_rfc3339();
        let transport = NowPlayingTransport::HttpOggOpus {
            stream_url: format!("/api/now-playing/stream?sessionId={session_id}"),
            mime_type: "audio/ogg; codecs=opus".to_owned(),
            audio_codec: "opus".to_owned(),
            sample_rate_hz: 48_000,
            channels: 2,
        };

        let previous_audio = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let prev = guard.active_audio_session_id.replace(session_arc);
            guard.snapshot = NowPlayingSnapshot {
                active: true,
                session_id: Some(session_id),
                media_type: Some(meta.media_type),
                target: None,
                state: NowPlayingState::Playing,
                title: Some(meta.title),
                artist: meta.artist,
                album: meta.album,
                source: Some(meta.source),
                requested_by: meta.requested_by,
                position_ms: Some(0),
                duration_ms: meta.duration_ms.filter(|&d| d > 0),
                has_video: false,
                listeners: self.audio_listeners.load(Ordering::Relaxed),
                transport: Some(transport),
                error: None,
                started_at: Some(now.clone()),
                updated_at: now,
            };
            prev
        };

        if let Some(prev_id) = previous_audio {
            let _ = self.audio_tx.send(LiveAudioChunk::EndOfSession {
                session_id: prev_id,
            });
        }

        self.snapshot()
    }

    /// Updates live progress of the active audio session without blocking.
    pub fn update_audio_progress(&self, position_ms: u64, duration_ms: Option<u64>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(
            guard.snapshot.media_type,
            Some(NowPlayingMediaType::Music | NowPlayingMediaType::Sound)
        ) {
            guard.snapshot.position_ms = Some(position_ms);
            if let Some(dur) = duration_ms.filter(|&d| d > 0) {
                guard.snapshot.duration_ms = Some(dur);
            }
            guard.snapshot.updated_at = Utc::now().to_rfc3339();
        }
    }

    /// Updates pause/resume state of the active audio session and returns the new snapshot.
    pub fn set_audio_paused(&self, paused: bool) -> Option<NowPlayingSnapshot> {
        let changed = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if matches!(
                guard.snapshot.media_type,
                Some(NowPlayingMediaType::Music | NowPlayingMediaType::Sound)
            ) && guard.snapshot.active
            {
                let next = if paused {
                    NowPlayingState::Paused
                } else {
                    NowPlayingState::Playing
                };
                if guard.snapshot.state == next {
                    false
                } else {
                    guard.snapshot.state = next;
                    guard.snapshot.updated_at = Utc::now().to_rfc3339();
                    true
                }
            } else {
                false
            }
        };
        changed.then(|| self.snapshot())
    }

    /// Ends the active audio session (normal completion, stop, or error) and notifies all
    /// connected browser audio streams with an Ogg `EOS`.
    pub fn end_audio_session(&self, error: Option<String>) -> NowPlayingSnapshot {
        let ended_id = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let prev = guard.active_audio_session_id.take();
            if matches!(
                guard.snapshot.media_type,
                Some(NowPlayingMediaType::Music | NowPlayingMediaType::Sound)
            ) {
                let mut idle = NowPlayingSnapshot::idle();
                if let Some(err_msg) = error {
                    idle.state = NowPlayingState::Error;
                    idle.error = Some(err_msg);
                }
                guard.snapshot = idle;
            }
            prev
        };

        if let Some(session_id) = ended_id {
            let _ = self
                .audio_tx
                .send(LiveAudioChunk::EndOfSession { session_id });
        }

        self.snapshot()
    }

    /// Updates the cached audio playback position so new or reconnecting WebSocket clients
    /// immediately receive an accurate progress snapshot.
    pub fn update_audio_position(&self, position_ms: u64, duration_ms: Option<u64>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.snapshot.active
            && matches!(
                guard.snapshot.media_type,
                Some(NowPlayingMediaType::Music | NowPlayingMediaType::Sound)
            )
        {
            guard.snapshot.position_ms = Some(position_ms);
            if let Some(dur) = duration_ms.filter(|&d| d > 0) {
                guard.snapshot.duration_ms = Some(dur);
            }
            guard.snapshot.updated_at = Utc::now().to_rfc3339();
        }
    }

    /// Updates the cached video playback position so new or reconnecting WebSocket clients
    /// immediately receive an accurate progress snapshot.
    pub fn update_video_position(&self, position_ms: u64, duration_ms: Option<u64>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.snapshot.active && guard.snapshot.media_type == Some(NowPlayingMediaType::Video) {
            guard.snapshot.position_ms = Some(position_ms);
            if let Some(dur) = duration_ms.filter(|&d| d > 0) {
                guard.snapshot.duration_ms = Some(dur);
            }
            guard.snapshot.updated_at = Utc::now().to_rfc3339();
        }
    }

    /// Non-blocking live Opus frame tap called from the `TeamSpeak` audio loop.
    /// Zero allocations when zero browser listeners are connected.
    pub fn publish_opus_frame(&self, frame: &[u8]) {
        if frame.is_empty() || self.audio_listeners.load(Ordering::Relaxed) == 0 {
            return;
        }
        let session_id = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active_audio_session_id.clone()
        };
        if let Some(session_id) = session_id {
            let _ = self.audio_tx.send(LiveAudioChunk::OpusFrame {
                session_id,
                data: Arc::from(frame),
            });
        }
    }

    /// Subscribes a browser listener to the currently active audio session.
    /// Enforces `MAX_BROWSER_AUDIO_LISTENERS` and validates optional `expected_session_id`.
    pub fn subscribe_audio(
        &self,
        expected_session_id: Option<&str>,
    ) -> Result<
        (
            String,
            broadcast::Receiver<LiveAudioChunk>,
            AudioListenerGuard,
        ),
        AudioSubscribeError,
    > {
        let active_id = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active_audio_session_id.clone()
        };
        let Some(active_id) = active_id else {
            return Err(AudioSubscribeError::NoActiveAudio);
        };
        if let Some(expected) = expected_session_id
            && expected != active_id.as_ref()
        {
            return Err(AudioSubscribeError::SessionMismatch);
        }

        loop {
            let current = self.audio_listeners.load(Ordering::SeqCst);
            if current >= MAX_BROWSER_AUDIO_LISTENERS {
                return Err(AudioSubscribeError::TooManyListeners {
                    max: MAX_BROWSER_AUDIO_LISTENERS,
                });
            }
            if self
                .audio_listeners
                .compare_exchange(current, current + 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                break;
            }
        }

        let guard = AudioListenerGuard {
            counter: Arc::clone(&self.audio_listeners),
        };
        Ok((active_id.to_string(), self.audio_tx.subscribe(), guard))
    }

    /// Starts a new video session backed by the shared `StreamForge` publisher / `WebM` muxer.
    pub fn start_video_session(&self, meta: VideoSessionMeta) -> NowPlayingSnapshot {
        let session_id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let transport = meta
            .transport_ready
            .then(|| video_transport_for_target(meta.target));

        let previous_audio = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let prev = guard.active_audio_session_id.take();
            guard.video_viewers = 0;
            guard.snapshot = NowPlayingSnapshot {
                active: true,
                session_id: Some(session_id),
                media_type: Some(NowPlayingMediaType::Video),
                target: meta.target,
                state: meta.state,
                title: Some(meta.title),
                artist: None,
                album: None,
                source: Some(meta.source),
                requested_by: meta.requested_by,
                position_ms: Some(0),
                duration_ms: meta.duration_ms.filter(|&d| d > 0),
                has_video: true,
                listeners: 0,
                transport,
                error: None,
                started_at: Some(now.clone()),
                updated_at: now,
            };
            prev
        };

        if let Some(prev_id) = previous_audio {
            let _ = self.audio_tx.send(LiveAudioChunk::EndOfSession {
                session_id: prev_id,
            });
        }

        self.snapshot()
    }

    /// Marks the active video session as `Playing` with its live transport attached.
    /// If no video session was pre-started in `Connecting` state, creates one now.
    pub fn activate_video_transport(&self, meta: VideoSessionMeta) -> NowPlayingSnapshot {
        let updated_existing = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.snapshot.active
                && guard.snapshot.media_type == Some(NowPlayingMediaType::Video)
            {
                guard.snapshot.state = NowPlayingState::Playing;
                guard.snapshot.target = meta.target.or(guard.snapshot.target);
                guard.snapshot.title = Some(meta.title.clone());
                guard.snapshot.source = Some(meta.source.clone());
                if let Some(dur) = meta.duration_ms.filter(|&d| d > 0) {
                    guard.snapshot.duration_ms = Some(dur);
                }
                guard.snapshot.transport = Some(video_transport_for_target(guard.snapshot.target));
                guard.snapshot.updated_at = Utc::now().to_rfc3339();
                true
            } else {
                false
            }
        };

        if updated_existing {
            self.snapshot()
        } else {
            self.start_video_session(VideoSessionMeta {
                state: NowPlayingState::Playing,
                transport_ready: true,
                ..meta
            })
        }
    }

    /// Updates live progress of the active video session without blocking.
    pub fn update_video_progress(&self, position_ms: u64, duration_ms: Option<u64>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.snapshot.active && guard.snapshot.media_type == Some(NowPlayingMediaType::Video) {
            guard.snapshot.position_ms = Some(position_ms);
            if let Some(dur) = duration_ms.filter(|&d| d > 0) {
                guard.snapshot.duration_ms = Some(dur);
            }
            guard.snapshot.updated_at = Utc::now().to_rfc3339();
        }
    }

    /// Updates state/progress/viewers of an active video session.
    /// Returns `Some(snapshot)` when the playback state changed (worth broadcasting).
    pub fn update_video_state(
        &self,
        state: NowPlayingState,
        position_ms: Option<u64>,
        duration_ms: Option<u64>,
        viewers: Option<usize>,
    ) -> Option<NowPlayingSnapshot> {
        let state_changed = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.snapshot.media_type != Some(NowPlayingMediaType::Video) {
                return None;
            }
            let changed = guard.snapshot.state != state;
            guard.snapshot.state = state;
            if let Some(pos) = position_ms {
                guard.snapshot.position_ms = Some(pos);
            }
            if let Some(dur) = duration_ms.filter(|&d| d > 0) {
                guard.snapshot.duration_ms = Some(dur);
            }
            if let Some(v) = viewers {
                guard.video_viewers = v;
                guard.snapshot.listeners = v;
            }
            guard.snapshot.updated_at = Utc::now().to_rfc3339();
            changed
        };
        state_changed.then(|| self.snapshot())
    }

    /// Ends the active video session (stop, completion, or error).
    pub fn end_video_session(&self, error: Option<String>) -> NowPlayingSnapshot {
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.snapshot.media_type == Some(NowPlayingMediaType::Video) {
                guard.video_viewers = 0;
                let mut idle = NowPlayingSnapshot::idle();
                if let Some(err_msg) = error {
                    idle.state = NowPlayingState::Error;
                    idle.error = Some(err_msg);
                }
                guard.snapshot = idle;
            }
        }
        self.snapshot()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSubscribeError {
    NoActiveAudio,
    SessionMismatch,
    TooManyListeners { max: usize },
}

fn video_transport_for_target(target: Option<MediaTarget>) -> NowPlayingTransport {
    if target == Some(MediaTarget::Discord) {
        NowPlayingTransport::HttpWebm {
            stream_url: "/api/now-playing/video/stream".to_owned(),
            mime_type: "video/webm; codecs=\"vp8, opus\"".to_owned(),
            audio_codec: "opus".to_owned(),
            video_codec: "vp8".to_owned(),
        }
    } else {
        video_webrtc_transport()
    }
}

fn video_webrtc_transport() -> NowPlayingTransport {
    NowPlayingTransport::WebRtc {
        audio_codec: "opus".to_owned(),
        video_codec: "vp8".to_owned(),
        offer_url: "/api/now-playing/video/offer".to_owned(),
        answer_url: "/api/now-playing/video/answer".to_owned(),
        ice_url: "/api/now-playing/video/ice".to_owned(),
        disconnect_url_template: "/api/now-playing/video/viewers/{viewerId}".to_owned(),
    }
}

/// Lightweight, pure-Rust RFC 7845 / RFC 3533 Ogg/Opus live page muxer.
/// Wraps incoming 20 ms stereo 48 kHz Opus packets into valid Ogg pages with standard CRC32.
#[derive(Debug, Clone)]
pub struct OggOpusMuxer {
    serial: u32,
    sequence: u32,
    granule_pos: u64,
}

impl OggOpusMuxer {
    #[must_use]
    pub const fn new(serial: u32) -> Self {
        Self {
            serial,
            sequence: 0,
            granule_pos: 0,
        }
    }

    /// Produces the mandatory RFC 7845 identification (`OpusHead`, BOS) and comment (`OpusTags`) pages.
    pub fn header_pages(&mut self) -> Vec<u8> {
        let mut opus_head = Vec::with_capacity(19);
        opus_head.extend_from_slice(b"OpusHead");
        opus_head.push(1); // Version 1
        opus_head.push(2); // Stereo (2 channels)
        opus_head.extend_from_slice(&OPUS_PRE_SKIP.to_le_bytes());
        opus_head.extend_from_slice(&48_000u32.to_le_bytes());
        opus_head.extend_from_slice(&0i16.to_le_bytes()); // Output gain = 0 dB
        opus_head.push(0); // Channel mapping family 0 (mono/stereo)

        let vendor = b"SoundBot";
        let mut opus_tags = Vec::with_capacity(16 + vendor.len());
        opus_tags.extend_from_slice(b"OpusTags");
        opus_tags.extend_from_slice(&u32::try_from(vendor.len()).unwrap_or(0).to_le_bytes());
        opus_tags.extend_from_slice(vendor);
        opus_tags.extend_from_slice(&0u32.to_le_bytes()); // 0 user comments

        let mut out = self.build_page(0x02, 0, &opus_head); // BOS
        out.extend_from_slice(&self.build_page(0x00, 0, &opus_tags));
        out
    }

    /// Wraps a single 20 ms Opus packet into an Ogg page and advances the granule position.
    pub fn frame_page(&mut self, opus_packet: &[u8]) -> Vec<u8> {
        self.granule_pos = self.granule_pos.saturating_add(OPUS_FRAME_SAMPLES_20MS);
        self.build_page(0x00, self.granule_pos, opus_packet)
    }

    /// Emits a terminating `EOS` Ogg page so the browser media element closes the stream cleanly.
    /// Per RFC 3533 §6, a page with no completed packets carries granule position `-1` (`u64::MAX`).
    pub fn eos_page(&mut self) -> Vec<u8> {
        self.build_page(0x04, u64::MAX, &[])
    }

    fn build_page(&mut self, header_type: u8, granule: u64, payload: &[u8]) -> Vec<u8> {
        let mut lacing = Vec::new();
        let mut remaining = payload.len();
        if remaining > 0 {
            while remaining >= 255 {
                lacing.push(255u8);
                remaining -= 255;
            }
            lacing.push(u8::try_from(remaining).unwrap_or(0));
        }

        let page_seq = self.sequence;
        self.sequence = self.sequence.wrapping_add(1);

        let mut page = Vec::with_capacity(27 + lacing.len() + payload.len());
        page.extend_from_slice(b"OggS");
        page.push(0); // Stream structure version
        page.push(header_type);
        page.extend_from_slice(&granule.to_le_bytes());
        page.extend_from_slice(&self.serial.to_le_bytes());
        page.extend_from_slice(&page_seq.to_le_bytes());
        page.extend_from_slice(&[0u8; 4]); // CRC placeholder
        page.push(u8::try_from(lacing.len()).unwrap_or(0));
        page.extend_from_slice(&lacing);
        page.extend_from_slice(payload);

        let crc = ogg_crc32(&page);
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        page
    }
}

fn ogg_crc32(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &byte in data {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1)
                ^ if crc & 0x8000_0000 != 0 {
                    0x04c1_1db7
                } else {
                    0
                };
        }
    }
    crc
}
