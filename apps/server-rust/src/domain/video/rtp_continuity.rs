use std::collections::HashMap;

/// RFC 7741 `PictureID` continuity across restarted VP8 encoders (exact parity with `video-vp8-continuity.ts`).
#[derive(Debug, Default)]
pub struct VideoVp8Continuity {
    timestamp: Option<u32>,
    picture_id: Option<u16>,
}

impl VideoVp8Continuity {
    pub fn segment(&mut self) {
        self.timestamp = None;
    }

    pub fn rewrite(&mut self, packet: &mut [u8], timestamp: u32) {
        let Some(offset) = picture_offset(packet) else {
            return;
        };
        let long = (packet[offset] & 0x80) != 0;
        if long && offset + 1 >= packet.len() {
            return;
        }
        let mask: u16 = if long { 0x7fff } else { 0x7f };
        let incoming = if long {
            u16::from_be_bytes([packet[offset], packet[offset + 1]]) & mask
        } else {
            u16::from(packet[offset]) & mask
        };

        let next_id = match self.picture_id {
            None => incoming,
            Some(current) if self.timestamp != Some(timestamp) => current.wrapping_add(1) & mask,
            Some(current) => current,
        };
        self.picture_id = Some(next_id);
        self.timestamp = Some(timestamp);

        if long {
            let encoded = (0x8000 | next_id).to_be_bytes();
            packet[offset] = encoded[0];
            packet[offset + 1] = encoded[1];
        } else {
            #[allow(clippy::cast_possible_truncation)]
            {
                packet[offset] = (next_id & mask) as u8;
            }
        }
    }
}

fn picture_offset(packet: &[u8]) -> Option<usize> {
    if packet.len() < 12 {
        return None;
    }
    let mut offset = 12 + usize::from(packet[0] & 0x0f) * 4;
    if (packet[0] & 0x10) != 0 {
        if offset + 4 > packet.len() {
            return None;
        }
        let ext_words = usize::from(u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]));
        offset += 4 + ext_words * 4;
    }
    if offset + 2 >= packet.len()
        || (packet[offset] & 0x80) == 0
        || (packet[offset + 1] & 0x80) == 0
    {
        return None;
    }
    Some(offset + 2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RtpTrackKind {
    Audio,
    Video,
}

#[derive(Debug, Clone, Copy)]
struct TrackState {
    sequence: u16,
    timestamp: u32,
    input: Option<u32>,
    base: u32,
    ssrc: u32,
}

/// Preserves RTP sequence/timestamp/SSRC continuity when `FFmpeg` restarts on seek.
#[derive(Debug)]
pub struct VideoRtpContinuity {
    fps: u32,
    vp8: VideoVp8Continuity,
    tracks: HashMap<RtpTrackKind, TrackState>,
}

impl VideoRtpContinuity {
    pub fn new(fps: u32) -> Self {
        Self {
            fps: fps.max(1),
            vp8: VideoVp8Continuity::default(),
            tracks: HashMap::new(),
        }
    }

    pub fn segment(&mut self) {
        self.vp8.segment();
        for track in self.tracks.values_mut() {
            track.input = None;
            track.base = track.timestamp;
        }
    }

    pub fn rewrite_packet(&mut self, kind: RtpTrackKind, input: &[u8]) -> Vec<u8> {
        if input.len() < 12 {
            return input.to_vec();
        }
        let mut packet = input.to_vec();
        let timestamp = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
        if kind == RtpTrackKind::Video {
            self.vp8.rewrite(&mut packet, timestamp);
        }

        let track = self.tracks.entry(kind).or_insert_with(|| TrackState {
            sequence: u16::from_be_bytes([packet[2], packet[3]]),
            timestamp,
            input: None,
            base: timestamp,
            ssrc: u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]]),
        });

        let input_base = *track.input.get_or_insert(timestamp);
        let step = match kind {
            RtpTrackKind::Audio => 960,
            RtpTrackKind::Video => 90_000 / self.fps,
        };
        track.timestamp = track
            .base
            .wrapping_add(timestamp.wrapping_sub(input_base))
            .wrapping_add(step);

        let seq = track.sequence;
        track.sequence = track.sequence.wrapping_add(1);

        packet[2..4].copy_from_slice(&seq.to_be_bytes());
        packet[4..8].copy_from_slice(&track.timestamp.to_be_bytes());
        packet[8..12].copy_from_slice(&track.ssrc.to_be_bytes());
        packet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_vp8_rtp(seq: u16, ts: u32, ssrc: u32, pic_id: u16) -> Vec<u8> {
        let mut pkt = vec![0u8; 16];
        pkt[0] = 0x80; // V=2
        pkt[1] = 96; // PT=96 (VP8)
        pkt[2..4].copy_from_slice(&seq.to_be_bytes());
        pkt[4..8].copy_from_slice(&ts.to_be_bytes());
        pkt[8..12].copy_from_slice(&ssrc.to_be_bytes());
        pkt[12] = 0x90; // X=1, S=1
        pkt[13] = 0x80; // I=1
        pkt[14..16].copy_from_slice(&(0x8000 | pic_id).to_be_bytes());
        pkt
    }

    #[test]
    fn preserves_monotonic_rtp_and_vp8_picture_id_across_seek_segment() {
        let mut cont = VideoRtpContinuity::new(24);
        let p1 = cont.rewrite_packet(RtpTrackKind::Video, &make_vp8_rtp(10, 1000, 0x1111, 5));
        assert_eq!(u16::from_be_bytes([p1[2], p1[3]]), 10);
        let ts1 = u32::from_be_bytes([p1[4], p1[5], p1[6], p1[7]]);
        assert_eq!(ts1, 1000 + 90_000 / 24);

        // Simulate FFmpeg restart after seek with reset seq/ts/ssrc/pic_id.
        cont.segment();
        let p2 = cont.rewrite_packet(RtpTrackKind::Video, &make_vp8_rtp(1, 0, 0x9999, 0));
        assert_eq!(u16::from_be_bytes([p2[2], p2[3]]), 11);
        assert_eq!(u32::from_be_bytes([p2[8], p2[9], p2[10], p2[11]]), 0x1111);
        assert_eq!(u16::from_be_bytes([p2[14], p2[15]]) & 0x7fff, 6);
        let ts2 = u32::from_be_bytes([p2[4], p2[5], p2[6], p2[7]]);
        assert!(ts2 > ts1);
    }
}
