/** RFC 7741 PictureID belongs to the publication, not each restarted encoder. */
export class VideoVp8Continuity {
  private timestamp?: number;
  private pictureId?: number;
  segment() {
    this.timestamp = undefined;
  }
  rewrite(packet: Buffer, timestamp: number) {
    const offset = this.pictureOffset(packet);
    if (offset === undefined) return;

    const long = Boolean(packet[offset]! & 0x80);
    if (long && offset + 1 >= packet.length) return;

    const mask = long ? 0x7fff : 0x7f;
    const incoming = long ? packet.readUInt16BE(offset) & mask : packet[offset]! & mask;
    if (this.pictureId === undefined) this.pictureId = incoming;
    else if (this.timestamp !== timestamp) this.pictureId = (this.pictureId + 1) & mask;
    this.timestamp = timestamp;
    if (long) packet.writeUInt16BE(0x8000 | this.pictureId, offset);
    else packet[offset] = this.pictureId & mask;
  }
  private pictureOffset(packet: Buffer) {
    let offset = 12 + (packet[0]! & 0x0f) * 4;
    if (packet[0]! & 0x10) {
      if (offset + 4 > packet.length) return;
      offset += 4 + packet.readUInt16BE(offset + 2) * 4;
    }

    // X enables the VP8 extension octet; I enables its PictureID field.
    if (offset + 2 >= packet.length || !(packet[offset]! & 0x80) || !(packet[offset + 1]! & 0x80))
      return;

    return offset + 2;
  }
}
