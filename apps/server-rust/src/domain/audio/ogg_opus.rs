use tokio::io::{AsyncRead, AsyncReadExt};

/// Incremental Ogg/Opus demuxer for reading raw 20ms Opus frames from `ffmpeg -f ogg pipe:1`.
pub struct OggOpusReader<R> {
    reader: R,
    pending: Vec<Vec<u8>>,
    cursor: usize,
    current_packet: Vec<u8>,
}

impl<R: AsyncRead + Unpin> OggOpusReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            pending: Vec::new(),
            cursor: 0,
            current_packet: Vec::new(),
        }
    }

    /// Reads the next raw Opus audio packet, automatically skipping `OpusHead` and `OpusTags`.
    /// Returns `Ok(None)` on EOF.
    pub async fn next_packet(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if self.cursor < self.pending.len() {
                let pkt = std::mem::take(&mut self.pending[self.cursor]);
                self.cursor += 1;
                if self.cursor == self.pending.len() {
                    self.pending.clear();
                    self.cursor = 0;
                }
                if pkt.starts_with(b"OpusHead") || pkt.starts_with(b"OpusTags") || pkt.is_empty() {
                    continue;
                }
                return Ok(Some(pkt));
            }

            if !self.read_next_page().await? {
                return Ok(None);
            }
        }
    }

    async fn read_next_page(&mut self) -> std::io::Result<bool> {
        let mut magic = [0u8; 4];
        match self.reader.read_exact(&mut magic).await {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(err) => return Err(err),
        }
        if &magic != b"OggS" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid Ogg page capture pattern",
            ));
        }

        let mut header = [0u8; 23];
        self.reader.read_exact(&mut header).await?;
        let header_type = header[1];
        let num_segments = usize::from(header[22]);

        let mut seg_table = vec![0u8; num_segments];
        self.reader.read_exact(&mut seg_table).await?;

        let body_len: usize = seg_table.iter().map(|&b| usize::from(b)).sum();
        let mut body = vec![0u8; body_len];
        self.reader.read_exact(&mut body).await?;

        if (header_type & 0x01) == 0 && !self.current_packet.is_empty() {
            // Fresh packet expected; flush any incomplete leftover.
            self.current_packet.clear();
        }

        let mut offset = 0usize;
        for &lace in &seg_table {
            let len = usize::from(lace);
            self.current_packet
                .extend_from_slice(&body[offset..offset + len]);
            offset += len;
            if lace < 255 {
                let pkt = std::mem::take(&mut self.current_packet);
                self.pending.push(pkt);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ogg_page(packets: &[&[u8]]) -> Vec<u8> {
        let mut seg_table = Vec::new();
        let mut body = Vec::new();
        for pkt in packets {
            let mut rem = *pkt;
            while rem.len() >= 255 {
                seg_table.push(255u8);
                body.extend_from_slice(&rem[..255]);
                rem = &rem[255..];
            }
            #[allow(clippy::cast_possible_truncation)]
            seg_table.push(rem.len() as u8);
            body.extend_from_slice(rem);
        }
        let mut page = Vec::new();
        page.extend_from_slice(b"OggS");
        page.extend_from_slice(&[0u8; 22]);
        #[allow(clippy::cast_possible_truncation)]
        page.push(seg_table.len() as u8);
        page.extend_from_slice(&seg_table);
        page.extend_from_slice(&body);
        page
    }

    #[tokio::test]
    async fn skips_opus_headers_and_yields_audio_frames() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&build_ogg_page(&[b"OpusHead\x01\x02"]));
        stream.extend_from_slice(&build_ogg_page(&[b"OpusTags\x00\x00"]));
        stream.extend_from_slice(&build_ogg_page(&[&[0xAA, 0xBB, 0xCC], &[0x11, 0x22]]));

        let mut reader = OggOpusReader::new(stream.as_slice());
        assert_eq!(
            reader.next_packet().await.expect("pkt1"),
            Some(vec![0xAA, 0xBB, 0xCC])
        );
        assert_eq!(
            reader.next_packet().await.expect("pkt2"),
            Some(vec![0x11, 0x22])
        );
        assert_eq!(reader.next_packet().await.expect("eof"), None);
    }
}
