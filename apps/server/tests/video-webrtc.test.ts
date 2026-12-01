import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

import { generateIdentity } from "@echosixhiya/teamspeak-client";
import { parseIdentity } from "@honeybbq/teamspeak/client";
import { MediaStream, MediaStreamTrack, RTCPeerConnection, RTCRtpCodecParameters } from "werift";

import { VideoRtpSource } from "../src/modules/video/services/video-rtp-source.js";

void test("identidade persistida do SDK anterior é preservada pelo cliente de vídeo", () => {
  const identity = generateIdentity(0).toString();
  assert.equal(parseIdentity(identity).export(), identity);
});

void test("MP4 headless envia áudio Opus e vídeo VP8 entre peers WebRTC reais", async () => {
  const dir = mkdtempSync(join(tmpdir(), "soundbot-webrtc-")),
    path = join(dir, "local.mp4");
  execFileSync("ffmpeg", [
    "-hide_banner",
    "-loglevel",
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
    "2",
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
  const publisher = new RTCPeerConnection({ iceServers: [], codecs }),
    viewer = new RTCPeerConnection({ iceServers: [], codecs });
  const audio = new MediaStreamTrack({ kind: "audio" }),
    video = new MediaStreamTrack({ kind: "video" });
  publisher.addTransceiver(audio, { direction: "sendonly" });
  publisher.addTransceiver(video, { direction: "sendonly" });

  const counts = { audio: 0, video: 0 };
  viewer.onTrack.subscribe((track) =>
    track.onReceiveRtp.subscribe(() => {
      counts[track.kind]++;
    }),
  );

  let failure: Error | undefined;
  let ended = false;
  const source = new VideoRtpSource(
    (kind, packet) => (kind === "audio" ? audio : video).writeRtp(packet),
    (error) => {
      failure = error;
      ended = true;
    },
  );
  try {
    await publisher.setLocalDescription(await publisher.createOffer());

    const offer = publisher.localDescription!;
    assert.ok(offer.sdp.includes("m=audio"));
    assert.ok(offer.sdp.includes("m=video"));
    await viewer.setRemoteDescription(offer);
    await viewer.setLocalDescription(await viewer.createAnswer());
    await publisher.setRemoteDescription(viewer.localDescription!);

    const deadline = Date.now() + 15000;

    while (publisher.connectionState !== "connected" && Date.now() < deadline) await delay(20);
    assert.equal(publisher.connectionState, "connected");
    await source.start(path, 2);

    while (!ended && Date.now() < deadline) await delay(20);
    assert.equal(ended, true);
    assert.equal(failure, undefined);
    assert.ok(counts.audio > 0, "Áudio recebido por SRTP");
    assert.ok(counts.video > 0, "Vídeo recebido por SRTP");
  } finally {
    source.close();
    await Promise.all([publisher.close(), viewer.close()]);
  }
});

void test("FFmpeg aplica volume real e seek preserva a parte correta do áudio", async () => {
  const { default: OpusScript } = await import("opusscript");
  const { RtpPacket } = await import("werift");
  const dir = mkdtempSync(join(tmpdir(), "soundbot-video-controls-"));
  const path = join(dir, "tone-then-silence.mp4");
  execFileSync("ffmpeg", [
    "-hide_banner",
    "-loglevel",
    "error",
    "-f",
    "lavfi",
    "-i",
    "testsrc=size=160x120:rate=10",
    "-f",
    "lavfi",
    "-i",
    "sine=frequency=440",
    "-af",
    "volume=0:enable='gte(t,1)'",
    "-t",
    "2",
    "-c:v",
    "mpeg4",
    "-c:a",
    "aac",
    path,
  ]);

  const capture = async (position: number, volume: number) => {
    const decoder = new OpusScript(48000, 2, OpusScript.Application.AUDIO);
    let energy = 0;
    let frames = 0;
    let source: VideoRtpSource | undefined;
    try {
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("Timeout FFmpeg controls")), 10000);
        source = new VideoRtpSource(
          (kind, packet) => {
            if (kind !== "audio") return;

            const pcm = decoder.decode(RtpPacket.deSerialize(packet).payload);
            frames++;
            if (frames <= 10) return;

            for (let i = 0; i < pcm.length; i += 2)
              energy = Math.max(energy, Math.abs(pcm.readInt16LE(i)));
          },
          (error) => {
            clearTimeout(timer);
            if (error) reject(error);
            else resolve();
          },
        );
        void source.start(path, 2, { position, volume }).catch(reject);
      });
      assert.ok(frames > 10, "Pacotes Opus reais recebidos");

      return energy;
    } finally {
      source?.close();
      decoder.delete();
    }
  };

  assert.ok((await capture(0, 100)) > 100, "Tom audível no começo");
  assert.ok((await capture(0, 0)) < 5, "Volume zero realmente silencia os samples Opus");
  assert.ok((await capture(1, 100)) < 5, "Seek pula o tom e começa na parte silenciosa");
});

void test("volume dinâmico muda samples Opus sem reiniciar vídeo nem reabrir a mídia", async () => {
  const { default: OpusScript } = await import("opusscript");
  const { RtpPacket } = await import("werift");
  const dir = mkdtempSync(join(tmpdir(), "soundbot-live-volume-"));
  const path = join(dir, "tone.mp4");
  execFileSync("ffmpeg", [
    "-hide_banner",
    "-loglevel",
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
    "3",
    "-c:v",
    "mpeg4",
    "-c:a",
    "aac",
    path,
  ]);

  const decoder = new OpusScript(48000, 2, OpusScript.Application.AUDIO);
  let source: VideoRtpSource | undefined;
  let frames = 0;
  const peaks = { initial: 0, muted: 0, restored: 0 };
  const videoSources = new Set<number>();
  try {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("Timeout live volume")), 10000);
      source = new VideoRtpSource(
        (kind, packet) => {
          const rtp = RtpPacket.deSerialize(packet);
          if (kind === "video") {
            videoSources.add(rtp.header.ssrc);

            return;
          }

          const pcm = decoder.decode(rtp.payload);
          frames++;
          if (frames === 30) source?.setVolume(0);
          if (frames === 70) source?.setVolume(100);

          const phase =
            frames < 30
              ? "initial"
              : frames >= 50 && frames < 70
                ? "muted"
                : frames >= 90
                  ? "restored"
                  : null;
          if (!phase) return;

          for (let i = 0; i < pcm.length; i += 2)
            peaks[phase] = Math.max(peaks[phase], Math.abs(pcm.readInt16LE(i)));
        },
        (error) => {
          clearTimeout(timer);
          if (error) reject(error);
          else resolve();
        },
      );
      void source.start(path, 3).catch(reject);
    });
    assert.ok(peaks.initial > 100);
    assert.ok(peaks.muted < 5, `Áudio silenciado: ${peaks.muted}`);
    assert.ok(peaks.restored > 100);
    assert.equal(videoSources.size, 1, "A mesma fonte RTP de vídeo permaneceu aberta");
  } finally {
    source?.close();
    decoder.delete();
  }
});

void test("sincronização A/V mantém áudio e vídeo dentro de 40 ms em WebRTC real", async () => {
  const { default: OpusScript } = await import("opusscript");
  const { performance } = await import("node:perf_hooks");
  const dir = mkdtempSync(join(tmpdir(), "soundbot-av-sync-"));
  const path = join(dir, "sync-ref.mp4");
  execFileSync("ffmpeg", [
    "-hide_banner",
    "-loglevel",
    "error",
    "-f",
    "lavfi",
    "-i",
    "color=c=black:s=320x180:r=24:d=4,drawbox=x=0:y=0:w=320:h=180:color=white:t=fill:enable='lt(mod(t\\,1)\\,0.05)'",
    "-f",
    "lavfi",
    "-i",
    "aevalsrc='if(lt(mod(t,1),0.05),0.8*sin(2*PI*1000*t),0)':s=48000:c=stereo:d=4",
    "-c:v",
    "libx264",
    "-preset",
    "ultrafast",
    "-pix_fmt",
    "yuv420p",
    "-c:a",
    "aac",
    "-movflags",
    "+faststart",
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
  const mediaStream = new MediaStream([audio, video]);
  publisher.addTransceiver(audio, { direction: "sendonly", streams: [mediaStream] });
  publisher.addTransceiver(video, { direction: "sendonly", streams: [mediaStream] });

  const decoder = new OpusScript(48000, 2, OpusScript.Application.AUDIO);
  const videoFlashes: { atMs: number; mediaMs: number }[] = [];
  const audioBeeps: { atMs: number; mediaMs: number }[] = [];
  let firstVTs: number | undefined;
  let firstATs: number | undefined;
  let curVTs: number | undefined;
  let curVBytes = 0;
  let curVAt = 0;
  let inFlash = false;
  let inBeep = false;
  const start = performance.now();

  viewer.onTrack.subscribe((track) => {
    track.onReceiveRtp.subscribe((rtp) => {
      const now = performance.now() - start;
      if (track.kind === "video") {
        const ts = rtp.header.timestamp;
        firstVTs ??= ts;
        if (curVTs !== ts) {
          if (curVTs !== undefined) {
            const mediaMs = (((curVTs - firstVTs) >>> 0) / 90000) * 1000;
            const isBig = curVBytes > 600;
            if (isBig && !inFlash) {
              videoFlashes.push({ atMs: curVAt, mediaMs });
              inFlash = true;
            } else if (!isBig) {
              inFlash = false;
            }
          }

          curVTs = ts;
          curVBytes = rtp.payload.length;
          curVAt = now;
        } else {
          curVBytes += rtp.payload.length;
        }
      } else {
        const ts = rtp.header.timestamp;
        firstATs ??= ts;

        const mediaMs = (((ts - firstATs) >>> 0) / 48000) * 1000;
        const pcm = decoder.decode(rtp.payload);
        let peak = 0;

        for (let i = 0; i < pcm.length; i += 2) peak = Math.max(peak, Math.abs(pcm.readInt16LE(i)));

        const isLoud = peak > 4000;
        if (isLoud && !inBeep) {
          audioBeeps.push({ atMs: now, mediaMs });
          inBeep = true;
        } else if (!isLoud) {
          inBeep = false;
        }
      }
    });
  });

  const source = new VideoRtpSource(
    (kind, packet) => (kind === "audio" ? audio : video).writeRtp(packet),
    () => {},
  );
  try {
    await publisher.setLocalDescription(await publisher.createOffer());
    assert.ok(publisher.localDescription!.sdp.includes("a=msid:"));
    await viewer.setRemoteDescription(publisher.localDescription!);
    await viewer.setLocalDescription(await viewer.createAnswer());
    await publisher.setRemoteDescription(viewer.localDescription!);

    const deadline = Date.now() + 15000;

    while (publisher.connectionState !== "connected" && Date.now() < deadline) await delay(20);
    await source.start(path, 4);
    await delay(3500);

    const offsets: number[] = [];

    for (const beep of audioBeeps) {
      const flash = videoFlashes.find((item) => Math.abs(item.mediaMs - beep.mediaMs) < 150);
      if (flash) offsets.push(Math.abs(beep.atMs - flash.atMs));
    }

    assert.ok(
      offsets.length >= 2,
      `Esperados >= 2 pares A/V sincronizados, obtido ${offsets.length}`,
    );

    const maxOffset = Math.max(...offsets);
    assert.ok(maxOffset < 40, `Desvio A/V acima de 40 ms: ${maxOffset.toFixed(1)} ms`);
  } finally {
    source.close();
    decoder.delete();
    await Promise.all([publisher.close(), viewer.close()]);
  }
});
