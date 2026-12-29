//! Platform-agnostic live `WebM` (EBML/Matroska) muxer for VP8 + Opus RTP packets.
//!
//! Depayloads encoded VP8 (RFC 7741) and Opus (RFC 7587) RTP packets already produced by
//! `StreamForge`'s `MixedAvSession` without any duplicate `FFmpeg` transcoding, producing a
//! standards-compliant `video/webm; codecs="vp8, opus"` byte stream suitable for HTTP
//! streaming / `MediaSource` Extensions (MSE) consumers with keyframe-aligned late-joiner
//! buffering, strictly monotonic Cluster timecodes, and bounded memory.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tokio::sync::broadcast;
use utoipa::ToSchema;

/// Bounded per-session live chunk broadcast capacity (~4-5 seconds at 24 fps + 50 audio pkt/s).
const STREAM_BROADCAST_CAPACITY: usize = 384;
/// Maximum GOP buffer size kept in memory for instant late-joiner startup (2 MiB).
const MAX_GOP_BUFFER_BYTES: usize = 2 * 1024 * 1024;
/// Maximum VP8 frame assembly buffer size (1 MiB) to guard against malformed streams.
const MAX_VP8_FRAME_BYTES: usize = 1024 * 1024;

/// Real server-side metrics observed by the live `WebM` muxer (never fabricated).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebmStreamMetrics {
    pub video_frames: u64,
    pub video_keyframes: u64,
    pub audio_frames: u64,
    pub bytes_muxed: u64,
    pub viewers: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_video_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_audio_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub av_skew_ms: Option<i64>,
}

/// A live `WebM` subscription returning the initialization segment, the latest keyframe-aligned
/// cluster chunks (for instant late-joiner playback), a live chunk receiver, and a RAII viewer
/// counter guard.
pub struct LiveWebmSubscription {
    pub init_segment: Arc<[u8]>,
    pub gop_chunks: Vec<Arc<[u8]>>,
    pub receiver: broadcast::Receiver<Arc<[u8]>>,
    _guard: LiveWebmViewerGuard,
}

struct LiveWebmViewerGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for LiveWebmViewerGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

struct MuxerState {
    vp8_buf: Vec<u8>,
    vp8_ts: Option<u32>,
    vp8_active: bool,
    started_with_keyframe: bool,
    video_base_ts: Option<u32>,
    audio_base_ts: Option<u32>,
    cluster_timecode_ms: Option<u64>,
    last_block_ts_ms: Option<u64>,
    last_video_ms: Option<u64>,
    last_audio_ms: Option<u64>,
    gop_chunks: Vec<Arc<[u8]>>,
    gop_bytes: usize,
}

impl MuxerState {
    fn new() -> Self {
        Self {
            vp8_buf: Vec::with_capacity(32 * 1024),
            vp8_ts: None,
            vp8_active: false,
            started_with_keyframe: false,
            video_base_ts: None,
            audio_base_ts: None,
            cluster_timecode_ms: None,
            last_block_ts_ms: None,
            last_video_ms: None,
            last_audio_ms: None,
            gop_chunks: Vec::new(),
            gop_bytes: 0,
        }
    }
}

/// Platform-agnostic live `WebM` (VP8 + Opus) broadcaster fed from a single `MixedAvSession`.
pub struct LiveWebmStream {
    init_segment: Arc<[u8]>,
    state: Mutex<MuxerState>,
    tx: broadcast::Sender<Arc<[u8]>>,
    viewers: Arc<AtomicUsize>,
    closed: AtomicBool,
    video_frames: AtomicU64,
    video_keyframes: AtomicU64,
    audio_frames: AtomicU64,
    bytes_muxed: AtomicU64,
}

impl LiveWebmStream {
    /// Creates a new live `WebM` broadcaster for the given video dimensions.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let init_segment = Arc::from(build_webm_init_segment(width, height).into_boxed_slice());
        let (tx, _) = broadcast::channel(STREAM_BROADCAST_CAPACITY);
        Self {
            init_segment,
            state: Mutex::new(MuxerState::new()),
            tx,
            viewers: Arc::new(AtomicUsize::new(0)),
            closed: AtomicBool::new(false),
            video_frames: AtomicU64::new(0),
            video_keyframes: AtomicU64::new(0),
            audio_frames: AtomicU64::new(0),
            bytes_muxed: AtomicU64::new(0),
        }
    }

    /// Returns the number of active subscribers consuming this live `WebM` stream.
    #[must_use]
    pub fn viewer_count(&self) -> usize {
        self.viewers.load(Ordering::SeqCst)
    }

    /// Returns real server-side muxer metrics for diagnostics.
    #[must_use]
    pub fn metrics(&self) -> WebmStreamMetrics {
        let (last_video_ms, last_audio_ms) = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (guard.last_video_ms, guard.last_audio_ms)
        };
        #[allow(clippy::cast_possible_wrap)]
        let av_skew_ms = match (last_video_ms, last_audio_ms) {
            (Some(v), Some(a)) => Some((v as i64).saturating_sub(a as i64)),
            _ => None,
        };
        WebmStreamMetrics {
            video_frames: self.video_frames.load(Ordering::Relaxed),
            video_keyframes: self.video_keyframes.load(Ordering::Relaxed),
            audio_frames: self.audio_frames.load(Ordering::Relaxed),
            bytes_muxed: self.bytes_muxed.load(Ordering::Relaxed),
            viewers: self.viewer_count(),
            last_video_ms,
            last_audio_ms,
            av_skew_ms,
        }
    }

    /// Returns `true` once the underlying media session has ended.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Subscribes a new viewer with the `WebM` init segment and latest keyframe-aligned GOP.
    /// Returns `None` if the stream has already been closed.
    pub fn subscribe(&self) -> Option<LiveWebmSubscription> {
        if self.closed.load(Ordering::SeqCst) {
            return None;
        }
        let gop_chunks = {
            let guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.gop_chunks.clone()
        };
        let receiver = self.tx.subscribe();
        self.viewers.fetch_add(1, Ordering::SeqCst);
        Some(LiveWebmSubscription {
            init_segment: Arc::clone(&self.init_segment),
            gop_chunks,
            receiver,
            _guard: LiveWebmViewerGuard {
                counter: Arc::clone(&self.viewers),
            },
        })
    }

    /// Feeds a VP8 RTP packet into the live `WebM` muxer.
    pub fn push_video_rtp(&self, rtp_packet: &[u8]) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let Some(parsed) = parse_rtp_packet(rtp_packet) else {
            return;
        };
        let Some((is_start, vp8_payload)) = parse_vp8_payload_descriptor(parsed.payload) else {
            return;
        };

        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if is_start {
            guard.vp8_buf.clear();
            guard.vp8_ts = Some(parsed.timestamp);
            guard.vp8_active = true;
        }

        if !guard.vp8_active || guard.vp8_ts != Some(parsed.timestamp) {
            return;
        }

        if guard.vp8_buf.len().saturating_add(vp8_payload.len()) > MAX_VP8_FRAME_BYTES {
            guard.vp8_buf.clear();
            guard.vp8_active = false;
            return;
        }
        guard.vp8_buf.extend_from_slice(vp8_payload);

        if !parsed.marker || guard.vp8_buf.is_empty() {
            return;
        }

        let frame = std::mem::take(&mut guard.vp8_buf);
        guard.vp8_active = false;

        let is_keyframe = (frame[0] & 0x01) == 0;
        if !guard.started_with_keyframe {
            if !is_keyframe {
                // Drop leading interframes until the first VP8 keyframe so decoders always start cleanly.
                return;
            }
            guard.started_with_keyframe = true;
        }

        let base_ts = *guard.video_base_ts.get_or_insert(parsed.timestamp);
        let raw_ts_ms = u64::from(parsed.timestamp.wrapping_sub(base_ts)) / 90;
        let ts_ms = raw_ts_ms
            .max(guard.last_video_ms.map_or(0, |prev| prev.saturating_add(1)))
            .max(guard.last_block_ts_ms.unwrap_or(0));
        guard.last_video_ms = Some(ts_ms);

        self.video_frames.fetch_add(1, Ordering::Relaxed);
        if is_keyframe {
            self.video_keyframes.fetch_add(1, Ordering::Relaxed);
        }

        self.emit_frame_locked(&mut guard, 1, ts_ms, is_keyframe, is_keyframe, &frame);
    }

    /// Feeds an Opus RTP packet into the live `WebM` muxer.
    pub fn push_audio_rtp(&self, rtp_packet: &[u8]) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let Some(parsed) = parse_rtp_packet(rtp_packet) else {
            return;
        };
        if parsed.payload.is_empty() {
            return;
        }

        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Wait until the first VP8 keyframe opens the first cluster so A/V start aligned at t=0.
        let Some(cluster_ts) = guard.cluster_timecode_ms else {
            return;
        };
        if !guard.started_with_keyframe {
            return;
        }

        let base_ts = *guard.audio_base_ts.get_or_insert(parsed.timestamp);
        let raw_ts_ms = u64::from(parsed.timestamp.wrapping_sub(base_ts)) / 48;
        // Enforce both Opus 20ms frame spacing (prev_audio + 20) so decoders never see
        // overlapping Opus DTS, and cluster-wide block monotonicity (last_block_ts_ms)
        // required by Chromium MSE WebMClusterParser.
        let ts_ms = raw_ts_ms
            .max(cluster_ts)
            .max(
                guard
                    .last_audio_ms
                    .map_or(0, |prev| prev.saturating_add(20)),
            )
            .max(guard.last_block_ts_ms.unwrap_or(0));
        guard.last_audio_ms = Some(ts_ms);

        self.audio_frames.fetch_add(1, Ordering::Relaxed);

        // Audio packets NEVER start a new cluster; timestamps are kept monotonically
        // non-decreasing across both tracks so Chromium MSE never sees an out-of-order block.
        self.emit_frame_locked(&mut guard, 2, ts_ms, true, false, parsed.payload);
    }

    /// Marks the stream closed so connected HTTP/MSE readers terminate cleanly.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.gop_chunks.clear();
        guard.gop_bytes = 0;
        let _ = self.tx.send(Arc::from(Vec::<u8>::new().into_boxed_slice()));
    }

    fn emit_frame_locked(
        &self,
        guard: &mut MuxerState,
        track_number: u8,
        ts_ms: u64,
        block_keyframe: bool,
        start_new_gop: bool,
        payload: &[u8],
    ) {
        let cluster_exceeded = guard
            .cluster_timecode_ms
            .is_some_and(|c| ts_ms.saturating_sub(c) > 30_000);
        let need_new_cluster =
            start_new_gop || guard.cluster_timecode_ms.is_none() || cluster_exceeded;

        let mut chunk = Vec::with_capacity(payload.len() + 32);
        if need_new_cluster {
            let monotonic_cluster_ts = ts_ms
                .max(guard.cluster_timecode_ms.unwrap_or(0))
                .max(guard.last_block_ts_ms.unwrap_or(0));
            guard.cluster_timecode_ms = Some(monotonic_cluster_ts);
            append_cluster_header(&mut chunk, monotonic_cluster_ts);
            if start_new_gop || guard.gop_chunks.is_empty() {
                guard.gop_chunks.clear();
                guard.gop_bytes = 0;
            }
        }

        let cluster_ts = guard.cluster_timecode_ms.unwrap_or(ts_ms);
        let effective_ts = ts_ms
            .max(cluster_ts)
            .max(guard.last_block_ts_ms.unwrap_or(0));
        let rel_u64 = effective_ts.saturating_sub(cluster_ts).min(32_767);
        let rel_ms = i16::try_from(rel_u64).unwrap_or(32_767);
        guard.last_block_ts_ms = Some(cluster_ts.saturating_add(rel_u64));
        append_simple_block(&mut chunk, track_number, rel_ms, block_keyframe, payload);

        let shared: Arc<[u8]> = Arc::from(chunk.into_boxed_slice());
        self.bytes_muxed
            .fetch_add(shared.len() as u64, Ordering::Relaxed);
        if guard.gop_bytes.saturating_add(shared.len()) <= MAX_GOP_BUFFER_BYTES {
            guard.gop_bytes += shared.len();
            guard.gop_chunks.push(Arc::clone(&shared));
        }
        let _ = self.tx.send(shared);
    }
}

struct ParsedRtp<'a> {
    marker: bool,
    timestamp: u32,
    payload: &'a [u8],
}

fn parse_rtp_packet(packet: &[u8]) -> Option<ParsedRtp<'_>> {
    if packet.len() < 12 || (packet[0] >> 6) != 2 {
        return None;
    }
    let has_padding = (packet[0] & 0x20) != 0;
    let has_extension = (packet[0] & 0x10) != 0;
    let csrc_count = usize::from(packet[0] & 0x0F);
    let marker = (packet[1] & 0x80) != 0;
    let timestamp = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);

    let mut offset = 12 + csrc_count * 4;
    if offset > packet.len() {
        return None;
    }
    if has_extension {
        if offset + 4 > packet.len() {
            return None;
        }
        let ext_words = usize::from(u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]));
        offset = offset.checked_add(4 + ext_words * 4)?;
        if offset > packet.len() {
            return None;
        }
    }
    let end = if has_padding {
        let pad_len = usize::from(*packet.last()?);
        if pad_len == 0 || pad_len > packet.len().saturating_sub(offset) {
            return None;
        }
        packet.len() - pad_len
    } else {
        packet.len()
    };

    Some(ParsedRtp {
        marker,
        timestamp,
        payload: &packet[offset..end],
    })
}

/// Parses an RFC 7741 VP8 RTP payload descriptor, returning `(is_start_of_partition_0, vp8_bytes)`.
fn parse_vp8_payload_descriptor(payload: &[u8]) -> Option<(bool, &[u8])> {
    if payload.is_empty() {
        return None;
    }
    let b0 = payload[0];
    let has_ext = (b0 & 0x80) != 0;
    let start_of_partition = (b0 & 0x10) != 0;
    let part_index = b0 & 0x07;
    let mut idx = 1usize;

    if has_ext {
        if idx >= payload.len() {
            return None;
        }
        let ext = payload[idx];
        idx += 1;
        let has_picture_id = (ext & 0x80) != 0;
        let has_tl0_pic_idx = (ext & 0x40) != 0;
        let has_tid_or_keyidx = (ext & 0x30) != 0;

        if has_picture_id {
            if idx >= payload.len() {
                return None;
            }
            let is_15_bit = (payload[idx] & 0x80) != 0;
            idx += if is_15_bit { 2 } else { 1 };
        }
        if has_tl0_pic_idx {
            idx += 1;
        }
        if has_tid_or_keyidx {
            idx += 1;
        }
    }

    if idx > payload.len() {
        return None;
    }
    Some((start_of_partition && part_index == 0, &payload[idx..]))
}

fn build_webm_init_segment(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);

    // EBML Header (0x1A45DFA3)
    let mut ebml = Vec::new();
    write_uint_element(&mut ebml, &[0x42, 0x86], 1); // EBMLVersion
    write_uint_element(&mut ebml, &[0x42, 0xF7], 1); // EBMLReadVersion
    write_uint_element(&mut ebml, &[0x42, 0xF2], 4); // EBMLMaxIDLength
    write_uint_element(&mut ebml, &[0x42, 0xF3], 8); // EBMLMaxSizeLength
    write_bytes_element(&mut ebml, &[0x42, 0x82], b"webm"); // DocType
    write_uint_element(&mut ebml, &[0x42, 0x87], 4); // DocTypeVersion
    write_uint_element(&mut ebml, &[0x42, 0x85], 2); // DocTypeReadVersion
    write_master_element(&mut out, &[0x1A, 0x45, 0xDF, 0xA3], &ebml);

    // Segment (0x18538067) with unknown size for live streaming
    out.extend_from_slice(&[0x18, 0x53, 0x80, 0x67]);
    out.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);

    // Info (0x1549A966)
    let mut info = Vec::new();
    write_uint_element(&mut info, &[0x2A, 0xD7, 0xB1], 1_000_000); // TimecodeScale = 1ms
    write_bytes_element(&mut info, &[0x4D, 0x80], b"soundbot-live"); // MuxingApp
    write_bytes_element(&mut info, &[0x57, 0x41], b"soundbot-live"); // WritingApp
    write_master_element(&mut out, &[0x15, 0x49, 0xA9, 0x66], &info);

    // Tracks (0x1654AE6B)
    let mut tracks = Vec::new();

    // Track 1: VP8 Video
    let mut video_settings = Vec::new();
    write_uint_element(&mut video_settings, &[0xB0], u64::from(width.max(1)));
    write_uint_element(&mut video_settings, &[0xBA], u64::from(height.max(1)));

    let mut video_track = Vec::new();
    write_uint_element(&mut video_track, &[0xD7], 1); // TrackNumber
    write_uint_element(&mut video_track, &[0x73, 0xC5], 1); // TrackUID
    write_uint_element(&mut video_track, &[0x83], 1); // TrackType = video
    write_bytes_element(&mut video_track, &[0x86], b"V_VP8"); // CodecID
    write_master_element(&mut video_track, &[0xE0], &video_settings);
    write_master_element(&mut tracks, &[0xAE], &video_track);

    // Track 2: Opus Audio (48 kHz stereo)
    let mut opus_head = Vec::with_capacity(19);
    opus_head.extend_from_slice(b"OpusHead");
    opus_head.push(1); // Version
    opus_head.push(2); // Channel count
    opus_head.extend_from_slice(&312u16.to_le_bytes()); // Pre-skip (6.5 ms @ 48 kHz)
    opus_head.extend_from_slice(&48_000u32.to_le_bytes()); // Input sample rate
    opus_head.extend_from_slice(&0i16.to_le_bytes()); // Output gain
    opus_head.push(0); // Channel mapping family

    let mut audio_settings = Vec::new();
    write_f64_element(&mut audio_settings, &[0xB5], 48_000.0); // SamplingFrequency
    write_uint_element(&mut audio_settings, &[0x9F], 2); // Channels

    let mut audio_track = Vec::new();
    write_uint_element(&mut audio_track, &[0xD7], 2); // TrackNumber
    write_uint_element(&mut audio_track, &[0x73, 0xC5], 2); // TrackUID
    write_uint_element(&mut audio_track, &[0x83], 2); // TrackType = audio
    write_bytes_element(&mut audio_track, &[0x86], b"A_OPUS"); // CodecID
    write_uint_element(&mut audio_track, &[0x56, 0xAA], 6_500_000); // CodecDelay (6.5 ms)
    write_uint_element(&mut audio_track, &[0x56, 0xBB], 80_000_000); // SeekPreRoll (80 ms)
    write_bytes_element(&mut audio_track, &[0x63, 0xA2], &opus_head); // CodecPrivate
    write_master_element(&mut audio_track, &[0xE1], &audio_settings);
    write_master_element(&mut tracks, &[0xAE], &audio_track);

    write_master_element(&mut out, &[0x16, 0x54, 0xAE, 0x6B], &tracks);
    out
}

fn append_cluster_header(out: &mut Vec<u8>, timecode_ms: u64) {
    // Cluster (0x1F43B675) with unknown size
    out.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75]);
    out.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    // Timecode (0xE7)
    write_uint_element(out, &[0xE7], timecode_ms);
}

fn append_simple_block(
    out: &mut Vec<u8>,
    track_number: u8,
    relative_timecode_ms: i16,
    keyframe: bool,
    payload: &[u8],
) {
    let block_len = 4 + payload.len();
    out.push(0xA3); // SimpleBlock ID
    write_vint_size(out, block_len as u64);
    out.push(0x80 | (track_number & 0x7F));
    out.extend_from_slice(&relative_timecode_ms.to_be_bytes());
    out.push(if keyframe { 0x80 } else { 0x00 });
    out.extend_from_slice(payload);
}

fn write_master_element(out: &mut Vec<u8>, id: &[u8], body: &[u8]) {
    out.extend_from_slice(id);
    write_vint_size(out, body.len() as u64);
    out.extend_from_slice(body);
}

fn write_bytes_element(out: &mut Vec<u8>, id: &[u8], data: &[u8]) {
    out.extend_from_slice(id);
    write_vint_size(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn write_uint_element(out: &mut Vec<u8>, id: &[u8], value: u64) {
    let bytes = value.to_be_bytes();
    let first_non_zero = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    let slice = &bytes[first_non_zero..];
    out.extend_from_slice(id);
    write_vint_size(out, slice.len() as u64);
    out.extend_from_slice(slice);
}

fn write_f64_element(out: &mut Vec<u8>, id: &[u8], value: f64) {
    out.extend_from_slice(id);
    write_vint_size(out, 8);
    out.extend_from_slice(&value.to_be_bytes());
}

fn write_vint_size(out: &mut Vec<u8>, size: u64) {
    if size < (1 << 7) - 1 {
        #[allow(clippy::cast_possible_truncation)]
        out.push(0x80 | (size as u8));
    } else if size < (1 << 14) - 1 {
        #[allow(clippy::cast_possible_truncation)]
        let val = 0x4000 | (size as u16);
        out.extend_from_slice(&val.to_be_bytes());
    } else if size < (1 << 21) - 1 {
        #[allow(clippy::cast_possible_truncation)]
        let val = 0x20_0000 | (size as u32);
        let bytes = val.to_be_bytes();
        out.extend_from_slice(&bytes[1..]);
    } else {
        #[allow(clippy::cast_possible_truncation)]
        let val = 0x1000_0000 | (size as u32);
        out.extend_from_slice(&val.to_be_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_vp8_rtp(ts: u32, marker: bool, start: bool, payload: &[u8]) -> Vec<u8> {
        let mut pkt = vec![0u8; 13 + payload.len()];
        pkt[0] = 0x80; // V=2
        pkt[1] = if marker { 0x80 | 0x60 } else { 0x60 };
        pkt[4..8].copy_from_slice(&ts.to_be_bytes());
        pkt[12] = if start { 0x10 } else { 0x00 }; // S bit
        pkt[13..].copy_from_slice(payload);
        pkt
    }

    fn make_opus_rtp(ts: u32, payload: &[u8]) -> Vec<u8> {
        let mut pkt = vec![0u8; 12 + payload.len()];
        pkt[0] = 0x80;
        pkt[1] = 111;
        pkt[4..8].copy_from_slice(&ts.to_be_bytes());
        pkt[12..].copy_from_slice(payload);
        pkt
    }

    #[test]
    fn builds_valid_webm_init_segment_with_vp8_and_opus_tracks() {
        let init = build_webm_init_segment(1280, 720);
        assert_eq!(&init[0..4], &[0x1A, 0x45, 0xDF, 0xA3]);
        assert!(init.windows(4).any(|w| w == b"webm"));
        assert!(init.windows(5).any(|w| w == b"V_VP8"));
        assert!(init.windows(6).any(|w| w == b"A_OPUS"));
        assert!(init.windows(8).any(|w| w == b"OpusHead"));
    }

    #[test]
    fn reassembles_vp8_keyframe_and_never_creates_backwards_clusters_for_lagging_audio() {
        let stream = LiveWebmStream::new(1280, 720);
        // Leading interframe before first keyframe must be dropped.
        stream.push_video_rtp(&make_vp8_rtp(80_000, true, true, &[0x11, 0x01]));
        assert_eq!(stream.metrics().video_frames, 0);

        // First keyframe at t=0.
        stream.push_video_rtp(&make_vp8_rtp(90_000, false, true, &[0x10, 0x01, 0x02]));
        stream.push_video_rtp(&make_vp8_rtp(90_000, true, false, &[0x03, 0x04]));
        // Audio at t=0.
        stream.push_audio_rtp(&make_opus_rtp(48_000, &[0xFC, 0xAA, 0xBB]));
        // Second keyframe at t=2000ms.
        stream.push_video_rtp(&make_vp8_rtp(270_000, true, true, &[0x10, 0x05, 0x06]));
        // Audio lagging behind at t=1980ms MUST NOT emit a backwards cluster or a block
        // with a timecode before the previous block (Chromium MSE WebMClusterParser rule).
        stream.push_audio_rtp(&make_opus_rtp(48_000 + 1980 * 48, &[0xFC, 0xCC]));
        assert_eq!(stream.metrics().audio_frames, 2);

        let late_joiner = stream.subscribe().expect("open stream");
        assert_eq!(stream.viewer_count(), 1);
        assert_eq!(late_joiner.gop_chunks.len(), 2);
        // First chunk in GOP starts with Cluster ID; second (lagging audio) is a SimpleBlock (0xA3) with rel_ms >= 0!
        assert_eq!(&late_joiner.gop_chunks[0][0..4], &[0x1F, 0x43, 0xB6, 0x75]);
        assert_eq!(late_joiner.gop_chunks[1][0], 0xA3);

        let metrics = stream.metrics();
        assert_eq!(metrics.video_frames, 2);
        assert_eq!(metrics.video_keyframes, 2);
        assert_eq!(metrics.audio_frames, 2);
        assert!(metrics.bytes_muxed > 0);

        drop(late_joiner);
        assert_eq!(stream.viewer_count(), 0);
    }

    #[test]
    fn close_prevents_new_subscriptions_and_notifies_viewers() {
        let stream = LiveWebmStream::new(1280, 720);
        let mut sub = stream.subscribe().expect("open");
        stream.close();
        assert!(stream.is_closed());
        assert!(stream.subscribe().is_none());
        let sentinel = sub.receiver.try_recv().expect("sentinel chunk");
        assert!(sentinel.is_empty());
    }
}
