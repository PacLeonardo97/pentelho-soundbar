import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

import { MediaStreamTrack, RTCPeerConnection, RTCRtpCodecParameters, Vp8RtpPayload } from "werift";

const dir = mkdtempSync(join(tmpdir(), "soundbot-seek-stream-"));
process.env.DATA_PATH = dir;
process.env.VIDEO_DEFAULT_WIDTH = "160";
process.env.VIDEO_DEFAULT_HEIGHT = "120";
process.env.VIDEO_DEFAULT_FPS = "10";

const { VideoStreamService } =
  await import("../src/modules/video/services/video-stream-service.js");
const { VideoRepository, publicVideo } =
  await import("../src/modules/video/repositories/video-repository.js");
const { db } = await import("../src/core.js");

async function waitFor(check: () => boolean) {
  const end = Date.now() + 8000;

  while (!check() && Date.now() < end) await delay(20);
  assert.ok(check(), "Expected media packets before timeout");
}

function ivf(frames: Buffer[]) {
  const header = Buffer.alloc(32);
  header.write("DKIF");
  header.writeUInt16LE(32, 6);
  header.write("VP80", 8);
  header.writeUInt16LE(160, 12);
  header.writeUInt16LE(120, 14);
  header.writeUInt32LE(10, 16);
  header.writeUInt32LE(1, 20);
  header.writeUInt32LE(frames.length, 24);

  return Buffer.concat([
    header,
    ...frames.flatMap((frame, index) => {
      const head = Buffer.alloc(12);
      head.writeUInt32LE(frame.length);
      head.writeBigUInt64LE(BigInt(index), 4);

      return [head, frame];
    }),
  ]);
}

void test("seek forward and backward keeps the same WebRTC peer and decodable video", async () => {
  const path = join(dir, "seek.mp4");
  execFileSync("ffmpeg", [
    "-v",
    "error",
    "-f",
    "lavfi",
    "-i",
    "testsrc=size=160x120:rate=10",
    "-f",
    "lavfi",
    "-i",
    "sine=frequency=440",
    "-t",
    "8",
    "-c:v",
    "mpeg4",
    "-c:a",
    "aac",
    path,
  ]);

  const codecs = {
    audio: [
      new RTCRtpCodecParameters({
        mimeType: "audio/opus",
        clockRate: 48000,
        channels: 2,
        payloadType: 111,
      }),
    ],
    video: [
      new RTCRtpCodecParameters({ mimeType: "video/VP8", clockRate: 90000, payloadType: 96 }),
    ],
  };
  const publisher = new RTCPeerConnection({ iceServers: [], codecs });
  const viewer = new RTCPeerConnection({ iceServers: [], codecs });
  const audio = new MediaStreamTrack({ kind: "audio" });
  const video = new MediaStreamTrack({ kind: "video" });
  publisher.addTransceiver(audio, { direction: "sendonly" });
  publisher.addTransceiver(video, { direction: "sendonly" });

  const frames: Buffer[] = [];
  const ids: number[] = [];
  let parts: Buffer[] = [];
  let audioPackets = 0;
  let starts = 0;
  let stops = 0;
  viewer.onTrack.subscribe((track) =>
    track.onReceiveRtp.subscribe((packet) => {
      if (track.kind === "audio") {
        audioPackets++;

        return;
      }

      const vp8 = Vp8RtpPayload.deSerialize(packet.payload);
      if (vp8.sBit && vp8.pid === 0) {
        parts = [];
        ids.push(vp8.pictureId!);
      }

      parts.push(vp8.payload);
      if (packet.header.marker) {
        frames.push(Buffer.concat(parts));
        parts = [];
      }
    }),
  );

  const catalog = new VideoRepository(db);
  const row = catalog.add({
    id: randomUUID(),
    title: "Seek regression",
    description: "",
    stored_filename: "seek.mp4",
    mime_type: "video/mp4",
    duration: 8,
    width: 160,
    height: 120,
    fps: 10,
    size_bytes: 1000,
  });
  const service = new VideoStreamService(catalog, (type) => {
    if (type === "video:started") starts++;
    if (type === "video:stopped") stops++;
  });
  try {
    await publisher.setLocalDescription(await publisher.createOffer());
    await viewer.setRemoteDescription(publisher.localDescription!);
    await viewer.setLocalDescription(await viewer.createAnswer());
    await publisher.setRemoteDescription(viewer.localDescription!);
    await waitFor(() => publisher.connectionState === "connected");

    // Bootstrap only the already-published session; exercise the actual seek/FFmpeg pipeline below.
    const peers = Reflect.get(service, "peers") as Set<{
      pc: RTCPeerConnection;
      audio: MediaStreamTrack;
      video: MediaStreamTrack;
      connected: boolean;
    }>;
    peers.add({ pc: publisher, audio, video, connected: true });
    Reflect.set(service, "launched", true);
    Reflect.set(service, "media", { path, remote: false, hasAudio: true });
    Object.assign(service.status, {
      state: "PLAYING",
      currentVideo: publicVideo(row),
      duration: 8,
      seekable: true,
    });

    for (const position of [0, 4, 1]) {
      const before = frames.length;
      const beforeAudio = audioPackets;
      await service.seek(position);
      await waitFor(() => frames.length >= before + 4 && audioPackets >= beforeAudio + 5);
      assert.equal(publisher.connectionState, "connected");
      assert.equal(service.status.state, "PLAYING");
      assert.ok(service.status.position >= position && service.status.position < position + 2);
    }

    assert.equal(stops, 0);
    assert.equal(starts, 1, "Seek must not create a new playback session");

    for (let index = 1; index < ids.length; index++)
      assert.equal(
        ids[index],
        (ids[index - 1]! + 1) & 0x7fff,
        "Receiver must see continuous VP8 PictureID across seeks",
      );
    assert.ok(
      frames.filter((frame) => (frame[0]! & 1) === 0).length >= 3,
      "Each restarted encoder supplies a keyframe",
    );
    execFileSync(
      "ffmpeg",
      ["-v", "error", "-xerror", "-f", "ivf", "-i", "pipe:0", "-f", "null", "-"],
      { input: ivf(frames), stdio: ["pipe", "ignore", "pipe"] },
    );
  } finally {
    await service.stop();
    await Promise.all([publisher.close(), viewer.close()]);
  }
});
