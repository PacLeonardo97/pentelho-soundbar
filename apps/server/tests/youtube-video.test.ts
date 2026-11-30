import assert from "node:assert/strict";
import { test } from "node:test";

import type { YoutubeResult } from "../src/modules/music/providers/music-providers.js";
import {
  youtubeMediaUrl,
  YouTubeVideoProvider,
  youtubeVideoUrl,
} from "../src/modules/video/providers/youtube-video-provider.js";
import { VideoRtpContinuity } from "../src/modules/video/services/video-rtp-continuity.js";

const id = "aqz-KE-bpKQ";
const url = `https://www.youtube.com/watch?v=${id}`;
const fixture: YoutubeResult = {
  id,
  title: "Big Buck Bunny",
  duration: 60,
  width: 1280,
  height: 720,
  requested_formats: [
    {
      duration: 60,
      vcodec: "vp9",
      acodec: "none",
      url: "https://r1.googlevideo.com/videoplayback?expire=1&sig=private",
    },
    {
      duration: 60,
      vcodec: "none",
      acodec: "opus",
      url: "https://r2.googlevideo.com/videoplayback?expire=1&sig=private",
    },
  ],
};
void test("YouTube canonicaliza URLs e rejeita SSRF, credenciais, playlists e hosts forjados", () => {
  assert.equal(youtubeVideoUrl(`https://youtu.be/${id}?t=20`), url);
  assert.equal(youtubeVideoUrl(`https://www.youtube.com/shorts/${id}`), url);

  for (const input of [
    "http://127.0.0.1/test",
    "https://youtube.com.evil.com/watch?v=" + id,
    "https://user:password@youtube.com/watch?v=" + id,
    "file:///etc/passwd",
    "https://youtube.com/playlist?list=abc",
  ])
    assert.throws(() => youtubeVideoUrl(input));

  for (const input of [
    "http://r1.googlevideo.com/video",
    "https://googlevideo.com.evil.com/video",
    "https://127.0.0.1/video",
  ])
    assert.throws(() => youtubeMediaUrl(input));
});
void test("YouTube pesquisa com cache e resolve tracks separadas sem expor URLs assinadas", async () => {
  let calls = 0;
  const provider = new YouTubeVideoProvider(async (target, _playlist, options) => {
    calls++;
    assert.ok(options?.timeoutMs);

    return target.startsWith("ytsearch") ? { duration: 0, entries: [fixture] } : fixture;
  });
  assert.equal((await provider.search("bunny"))[0]?.sourceUrl, url);
  await provider.search("bunny");
  assert.equal(calls, 1);

  const resolved = await provider.resolve(url);
  assert.equal(resolved.source.hasAudio, true);
  assert.ok(resolved.source.audioPath);
  assert.equal(JSON.stringify(resolved.video).includes("sig=private"), false);
  await provider.resolve(url);
  assert.equal(calls, 3, "Fontes são resolvidas novamente para renovar URLs temporárias");
});
void test("YouTube rejeita DRM/live e sanitiza erros do extrator", async () => {
  for (const invalid of [{ has_drm: true }, { is_live: true }, { duration: 0 }]) {
    const provider = new YouTubeVideoProvider(async () => ({ ...fixture, ...invalid }));
    await assert.rejects(provider.resolve(url), /gravados/);
  }

  const provider = new YouTubeVideoProvider(() =>
    Promise.reject(new Error("https://cdn/?sig=private")),
  );
  await assert.rejects(provider.resolve(url), (error: Error) => !error.message.includes("private"));
});
void test("RTP preserva sequência, SSRC e timestamps após seek e alteração de volume", () => {
  const continuity = new VideoRtpContinuity();
  const packet = (timestamp: number, sequence: number, ssrc: number) => {
    const data = Buffer.alloc(12);
    data.writeUInt32BE(timestamp, 4);
    data.writeUInt16BE(sequence, 2);
    data.writeUInt32BE(ssrc, 8);

    return data;
  };

  const first = continuity.packet("video", packet(1000, 65535, 42));
  continuity.segment();

  const second = continuity.packet("video", packet(900000, 1, 66));
  assert.equal(second.readUInt16BE(2), 0);
  assert.equal(second.readUInt32BE(8), 42);
  assert.ok(second.readUInt32BE(4) > first.readUInt32BE(4));
});

void test("busca do YouTube encaminha cancelamento ao executor compartilhado", async () => {
  const controller = new AbortController();
  const provider = new YouTubeVideoProvider((_target, _playlist, options) => {
    assert.equal(options?.signal, controller.signal);

    return new Promise((_resolve, reject) => {
      options?.signal?.addEventListener("abort", () => reject(new Error("cancelled")), {
        once: true,
      });
    });
  });
  const pending = provider.search("bunny", controller.signal);
  controller.abort();
  await assert.rejects(pending, /cancelada/);
});
