import assert from "node:assert/strict";
import { test } from "node:test";

import { VideoRtpContinuity } from "../src/modules/video/services/video-rtp-continuity.js";

function packet(timestamp: number, picture: number, sequence = 0, long = true) {
  const header = Buffer.alloc(12);
  header[0] = 0x80;
  header[1] = 96;
  header.writeUInt16BE(sequence, 2);
  header.writeUInt32BE(timestamp, 4);
  header.writeUInt32BE(42, 8);

  const descriptor = long
    ? Buffer.from([0x90, 0x80, 0x80 | (picture >> 8), picture & 0xff])
    : Buffer.from([0x90, 0x80, picture & 0x7f]);

  return Buffer.concat([header, descriptor, Buffer.from([0, 0, 0, 0x9d, 0x01, 0x2a])]);
}

const picture = (packet: Buffer) =>
  packet[14]! & 0x80 ? packet.readUInt16BE(14) & 0x7fff : packet[14]!;
void test("seek keeps VP8 PictureID continuous when FFmpeg restarts at zero", () => {
  const continuity = new VideoRtpContinuity();
  const first = continuity.packet("video", packet(1000, 0));
  const second = continuity.packet("video", packet(4000, 1));
  assert.equal(picture(first), 0);
  assert.equal(picture(second), 1);
  continuity.segment();

  const forward = continuity.packet("video", packet(900000, 0));
  assert.equal(picture(forward), 2);
  assert.equal(
    picture(continuity.packet("video", packet(900000, 0, 1))),
    2,
    "Fragments share one PictureID",
  );
  assert.equal(picture(continuity.packet("video", packet(903000, 1, 2))), 3);
  continuity.segment();

  const backward = continuity.packet("video", packet(100, 0));
  assert.equal(picture(backward), 4);
  assert.equal(backward.readUInt32BE(8), 42);
  assert.ok(backward.readUInt32BE(4) > forward.readUInt32BE(4));
});
void test("PictureID wraps at the negotiated width and never rewrites encoded VP8 frames", () => {
  for (const long of [false, true]) {
    const continuity = new VideoRtpContinuity();
    const mask = long ? 0x7fff : 0x7f;
    const last = packet(1000, mask, 0, long);
    const original = Buffer.from(last);
    assert.equal(picture(continuity.packet("video", last)), mask);
    assert.deepEqual(last, original);
    continuity.segment();

    const input = packet(100, 0, 1, long);
    const output = continuity.packet("video", input);
    assert.equal(picture(output), 0);
    assert.deepEqual(output.subarray(long ? 16 : 15), input.subarray(long ? 16 : 15));
  }
});
