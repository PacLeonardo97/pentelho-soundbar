import { VideoVp8Continuity } from "./video-vp8-continuity.js";

/** Preserve a receiver's RTP sequence/timestamp timeline when FFmpeg is restarted. */
export class VideoRtpContinuity {
  private readonly vp8 = new VideoVp8Continuity();
  private readonly tracks = new Map<
    string,
    { sequence: number; timestamp: number; input?: number; base: number; ssrc: number }
  >();
  constructor(private readonly fps = 30) {}
  segment() {
    this.vp8.segment();

    for (const track of this.tracks.values()) {
      track.input = undefined;
      track.base = track.timestamp;
    }
  }
  packet(kind: "audio" | "video", input: Buffer) {
    if (input.length < 12) return input;

    const packet = Buffer.from(input);
    const timestamp = packet.readUInt32BE(4);
    if (kind === "video") this.vp8.rewrite(packet, timestamp);

    let track = this.tracks.get(kind);
    if (!track) {
      track = {
        sequence: packet.readUInt16BE(2),
        timestamp,
        base: timestamp,
        ssrc: packet.readUInt32BE(8),
      };
      this.tracks.set(kind, track);
    }

    track.input ??= timestamp;
    track.timestamp =
      (track.base +
        ((timestamp - track.input) >>> 0) +
        (kind === "audio" ? 960 : 90000 / this.fps)) >>>
      0;
    packet.writeUInt16BE(track.sequence++ & 0xffff, 2);
    packet.writeUInt32BE(track.timestamp, 4);
    packet.writeUInt32BE(track.ssrc, 8);

    return packet;
  }
}
