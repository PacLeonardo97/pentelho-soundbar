#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RtpTrackKind {
    Audio,
    Video,
}

/// Preserve `SoundBot`'s initial timestamp offset while delegating track continuity.
pub struct VideoRtpContinuity {
    video: streamforge_rs::rtp::Continuity,
    audio: streamforge_rs::rtp::Continuity,
    video_step: u32,
}
impl std::fmt::Debug for VideoRtpContinuity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VideoRtpContinuity")
            .finish_non_exhaustive()
    }
}
impl VideoRtpContinuity {
    pub fn new(fps: u32) -> Self {
        let video_step = (90_000 / fps.max(1)).max(1);
        Self {
            video: streamforge_rs::rtp::Continuity::new(
                streamforge_rs::rtp::Codec::Vp8,
                video_step,
            )
            .expect("positive video timestamp step"),
            audio: streamforge_rs::rtp::Continuity::new(streamforge_rs::rtp::Codec::Opus, 960)
                .expect("positive audio timestamp step"),
            video_step,
        }
    }
    pub fn segment(&mut self) {
        self.video.segment();
        self.audio.segment();
    }
    pub fn rewrite_packet(&mut self, kind: RtpTrackKind, input: &[u8]) -> Vec<u8> {
        let mut packet = input.to_vec();
        let (track, step) = match kind {
            RtpTrackKind::Audio => (&mut self.audio, 960),
            RtpTrackKind::Video => (&mut self.video, self.video_step),
        };
        if let Err(error) = track.rewrite(&mut packet) {
            tracing::warn!(%error, "Rejected malformed RTP packet before publication");
            return Vec::new();
        }
        let timestamp =
            u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]).wrapping_add(step);
        packet[4..8].copy_from_slice(&timestamp.to_be_bytes());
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
