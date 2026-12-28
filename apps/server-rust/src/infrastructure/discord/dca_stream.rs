//! Lock-free bounded DCA1 live stream feeding 20 ms 48 kHz stereo Opus frames into Songbird
//! without decoding or re-encoding.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use songbird::input::core::io::MediaSource;

/// Capacity of the bounded per-session Opus frame queue (~640 ms at 20 ms/frame).
pub const DISCORD_OPUS_QUEUE_CAPACITY: usize = 32;

/// Idle duration after which the live DCA track ends cleanly so Discord turns off the
/// bot's speaking indicator until the next sound, music, or video starts.
const IDLE_EOF_TIMEOUT: Duration = Duration::from_millis(600);

/// Valid DCA1 metadata JSON matching Songbird's `DcaMetadata` schema so `DcaReader`
/// configures 48 kHz stereo Opus direct passthrough without re-encoding.
const DCA1_METADATA_JSON: &[u8] = br#"{"dca":{"version":1,"tool":{"name":"pentelho-soundbar","version":"1.0"}},"opus":{"mode":"audio","sample_rate":48000,"frame_size":960,"abr":64000,"vbr":true,"channels":2}}"#;

fn build_dca1_header() -> Vec<u8> {
    let mut header = Vec::with_capacity(8 + DCA1_METADATA_JSON.len());
    header.extend_from_slice(b"DCA1");
    #[allow(clippy::cast_possible_truncation)]
    let json_len = DCA1_METADATA_JSON.len() as u32;
    header.extend_from_slice(&json_len.to_le_bytes());
    header.extend_from_slice(DCA1_METADATA_JSON);
    header
}

/// Pair of sender and live `MediaSource` for pushing raw 20 ms Opus frames to Songbird.
#[must_use]
pub fn live_dca_channel() -> (SyncSender<Arc<[u8]>>, LiveDcaMediaSource) {
    let (tx, rx) = sync_channel(DISCORD_OPUS_QUEUE_CAPACITY);
    (tx, LiveDcaMediaSource::new(rx))
}

/// Streaming `MediaSource` that emits a DCA1 header followed by `[i16 LE len][opus_frame]`
/// records read from a bounded channel.
pub struct LiveDcaMediaSource {
    rx: Mutex<Receiver<Arc<[u8]>>>,
    buf: Vec<u8>,
    pos: usize,
    idle_timeout: Duration,
}

impl LiveDcaMediaSource {
    #[must_use]
    pub fn new(rx: Receiver<Arc<[u8]>>) -> Self {
        Self::with_idle_timeout(rx, IDLE_EOF_TIMEOUT)
    }

    #[must_use]
    pub fn with_idle_timeout(rx: Receiver<Arc<[u8]>>, idle_timeout: Duration) -> Self {
        Self {
            rx: Mutex::new(rx),
            buf: build_dca1_header(),
            pos: 0,
            idle_timeout,
        }
    }
}

impl Read for LiveDcaMediaSource {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }

        loop {
            if self.pos < self.buf.len() {
                let remaining = &self.buf[self.pos..];
                let to_copy = remaining.len().min(out.len());
                out[..to_copy].copy_from_slice(&remaining[..to_copy]);
                self.pos += to_copy;
                if self.pos >= self.buf.len() {
                    self.buf.clear();
                    self.pos = 0;
                }
                return Ok(to_copy);
            }

            let next = self
                .rx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv_timeout(self.idle_timeout);
            match next {
                Ok(frame) => {
                    if frame.is_empty() {
                        continue;
                    }
                    let Ok(frame_len) = i16::try_from(frame.len()) else {
                        continue;
                    };
                    self.buf.clear();
                    self.buf.reserve(2 + frame.len());
                    self.buf.extend_from_slice(&frame_len.to_le_bytes());
                    self.buf.extend_from_slice(&frame);
                    self.pos = 0;
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    return Ok(0);
                }
            }
        }
    }
}

impl Seek for LiveDcaMediaSource {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "live DCA stream is not seekable",
        ))
    }
}

impl MediaSource for LiveDcaMediaSource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use songbird::input::codecs::{get_codec_registry, get_probe};
    use songbird::input::{AudioStream, LiveInput};

    use super::*;

    /// Valid 3-byte Opus silence frame (20 ms, 48 kHz, stereo).
    const OPUS_SILENCE_20MS: [u8; 3] = [0xF8, 0xFF, 0xFE];

    #[test]
    fn emits_dca1_header_length_prefixed_frames_and_clean_eof_on_idle() {
        let (tx, rx) = sync_channel(4);
        let mut source = LiveDcaMediaSource::with_idle_timeout(rx, Duration::from_millis(20));
        tx.send(Arc::from(OPUS_SILENCE_20MS)).unwrap();
        drop(tx);

        let expected_header = build_dca1_header();
        let mut all = Vec::new();
        source.read_to_end(&mut all).unwrap();
        assert_eq!(&all[..expected_header.len()], expected_header.as_slice());
        let frame_start = expected_header.len();
        assert_eq!(&all[frame_start..frame_start + 2], &3i16.to_le_bytes());
        assert_eq!(&all[frame_start + 2..frame_start + 5], &OPUS_SILENCE_20MS);
        assert!(!source.is_seekable());
        assert_eq!(source.byte_len(), None);
    }

    #[test]
    fn songbird_dca_reader_promotes_and_reads_live_opus_packets() {
        let (tx, rx) = sync_channel(4);
        let source = LiveDcaMediaSource::with_idle_timeout(rx, Duration::from_millis(50));
        tx.send(Arc::from(OPUS_SILENCE_20MS)).unwrap();
        tx.send(Arc::from(OPUS_SILENCE_20MS)).unwrap();
        drop(tx);

        let promoted = LiveInput::Raw(AudioStream {
            input: Box::new(source),
        })
        .promote(get_codec_registry(), get_probe())
        .expect("Songbird DcaReader must accept LiveDcaMediaSource");

        let LiveInput::Parsed(mut parsed) = promoted else {
            panic!("expected LiveInput::Parsed");
        };

        let pkt1 = parsed.format.next_packet().expect("first Opus packet");
        assert_eq!(pkt1.buf(), &OPUS_SILENCE_20MS);
        assert_eq!(pkt1.dur, 960);

        let pkt2 = parsed.format.next_packet().expect("second Opus packet");
        assert_eq!(pkt2.buf(), &OPUS_SILENCE_20MS);
        assert_eq!(pkt2.dur, 960);
    }
}
