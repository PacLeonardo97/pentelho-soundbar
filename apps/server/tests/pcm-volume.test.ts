import assert from "node:assert/strict";
import { test } from "node:test";

import { applyPcmVolume } from "../src/pcm-volume.js";

void test("volume de música aplica 20% ao PCM sem alterar o quadro original", () => {
  const frame = Buffer.alloc(4);
  frame.writeInt16LE(10000, 0);
  frame.writeInt16LE(-10000, 2);

  const reduced = applyPcmVolume(frame, 20);
  assert.equal(reduced.readInt16LE(0), 2000);
  assert.equal(reduced.readInt16LE(2), -2000);
  assert.equal(frame.readInt16LE(0), 10000);
});

void test("volume zero silencia e volume cem preserva o quadro", () => {
  const frame = Buffer.alloc(2);
  frame.writeInt16LE(12000, 0);
  assert.equal(applyPcmVolume(frame, 0).readInt16LE(0), 0);
  assert.equal(applyPcmVolume(frame, 100), frame);
});
