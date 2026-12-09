use std::io;
use streamforge_rs::{
    CancellationToken, Error,
    ffmpeg::ogg_opus::{Config, OggOpusReader as MediaReader},
};
use tokio::io::AsyncRead;

/// Application adapter for raw `TeamSpeak` packets from the shared bounded demuxer.
/// Coded packets remain intact: Ogg pre-skip/EOS trimming is not represented by
/// `TeamSpeak` raw Opus delivery. The producer still selects 20 ms coded frames.
pub struct OggOpusReader<R> {
    reader: MediaReader<R>,
    cancel: CancellationToken,
}

fn io_error(error: Error) -> io::Error {
    match error {
        Error::Io(error) => error,
        Error::Timeout => io::Error::new(io::ErrorKind::TimedOut, error),
        Error::Cancelled => io::Error::new(io::ErrorKind::Interrupted, error),
        _ => io::Error::new(io::ErrorKind::InvalidData, error),
    }
}

impl<R: AsyncRead + Unpin> OggOpusReader<R> {
    /// Apply the library's packet budget and ten-second incomplete-read deadline.
    /// Dropping a pending read terminates that reader rather than reusing a partial page.
    pub fn new(reader: R) -> io::Result<Self> {
        Self::with_timeout(reader, Config::default().timeout)
    }

    /// Creates a bounded reader with an explicit read-inactivity timeout (e.g. 30s for cold
    /// `yt-dlp` music startup while still bounding stalls).
    pub fn with_timeout(reader: R, timeout: std::time::Duration) -> io::Result<Self> {
        let cfg = Config {
            timeout,
            ..Config::default()
        };
        Ok(Self {
            reader: MediaReader::new(reader, cfg).map_err(io_error)?,
            cancel: CancellationToken::new(),
        })
    }

    /// Skip validated headers and return the next unchanged compressed packet.
    /// Malformed, truncated, oversized or stalled input is an explicit error.
    pub async fn next_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.reader
            .next_packet(&self.cancel)
            .await
            .map(|packet| packet.map(|packet| packet.data))
            .map_err(io_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(sequence: u32, flags: u8, granule: u64, packets: &[&[u8]]) -> Vec<u8> {
        let mut page = b"OggS\x00".to_vec();
        page.push(flags);
        page.extend_from_slice(&granule.to_le_bytes());
        page.extend_from_slice(&42u32.to_le_bytes());
        page.extend_from_slice(&sequence.to_le_bytes());
        page.extend_from_slice(&[0; 4]);
        page.push(u8::try_from(packets.len()).unwrap());
        for packet in packets {
            page.push(u8::try_from(packet.len()).unwrap());
        }
        for packet in packets {
            page.extend_from_slice(packet);
        }
        let mut crc = 0u32;
        for byte in &page {
            crc ^= u32::from(*byte) << 24;
            for _ in 0..8 {
                crc = (crc << 1)
                    ^ if crc & 0x8000_0000 != 0 {
                        0x04c1_1db7
                    } else {
                        0
                    };
            }
        }
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        page
    }

    fn fixture() -> Vec<u8> {
        let mut head = b"OpusHead\x01\x01\x00\x00".to_vec();
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        let tags = b"OpusTags\x00\x00\x00\x00\x00\x00\x00\x00";
        [
            page(0, 2, 0, &[&head]),
            page(1, 0, 0, &[tags]),
            page(2, 4, 1920, &[&[0xf8, 0xff, 0xfe], &[0xf8, 0xff, 0xfe]]),
        ]
        .concat()
    }

    #[tokio::test]
    async fn skips_opus_headers_and_yields_audio_frames() {
        let stream = fixture();
        let mut reader = OggOpusReader::new(stream.as_slice()).unwrap();
        assert_eq!(
            reader.next_packet().await.unwrap(),
            Some(vec![0xf8, 0xff, 0xfe])
        );
        assert_eq!(
            reader.next_packet().await.unwrap(),
            Some(vec![0xf8, 0xff, 0xfe])
        );
        assert_eq!(reader.next_packet().await.unwrap(), None);
    }

    #[tokio::test]
    async fn malformed_and_truncated_pages_are_errors_instead_of_clean_eof() {
        let original = fixture();
        let mut corrupted = original.clone();
        *corrupted.last_mut().unwrap() ^= 1;
        let mut reader = OggOpusReader::new(corrupted.as_slice()).unwrap();
        assert_eq!(
            reader.next_packet().await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let truncated = &original[..original.len() - 1];
        let mut reader = OggOpusReader::new(truncated).unwrap();
        assert!(reader.next_packet().await.is_err());
    }
}
