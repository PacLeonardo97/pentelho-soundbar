import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import Fastify from "fastify";

process.env.DATA_PATH = mkdtempSync(join(tmpdir(), "soundbot-torrent-api-"));

const { db } = await import("../src/core.js");
const { settings } = await import("../src/config/settings.js");
const { registerVideoModule } = await import("../src/modules/video/index.js");
const { TorrentVideoProvider } = await import("../src/modules/video/torrent/provider.js");
const { TorrentSourceRepository } =
  await import("../src/modules/video/torrent/source-repository.js");
const { YouTubeVideoProvider } =
  await import("../src/modules/video/providers/youtube-video-provider.js");

void test("torrent REST resolution, paginated selection and persistent existing queue", async () => {
  const app = Fastify();
  settings.torrentEnabled = true;

  let opened = 0;
  const receivedMagnets: string[] = [];
  const hash = "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c";
  const engine = {
    metadata: async (inputMagnet: string) => {
      receivedMagnets.push(inputMagnet);

      return {
        infoHash: hash,
        name: "Big Buck Bunny",
        totalBytes: 500,
        peers: 1,
        files: [
          { index: 2, name: "one.mp4", path: "one.mp4", sizeBytes: 200 },
          { index: 4, name: "two.mkv", path: "two.mkv", sizeBytes: 300 },
        ],
      };
    },
    open: async () => {
      opened++;
      throw new Error("Queue must not download content");
    },
  };
  const torrent = new TorrentVideoProvider(new TorrentSourceRepository(db), engine);
  const youtube = new YouTubeVideoProvider(async () => ({
    id: "abcdefghijk",
    title: "YT regression",
    duration: 30,
  }));
  await registerVideoModule(app, db, () => {}, youtube, torrent);
  try {
    const bigBuckBunny =
      "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny" +
      "&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337" +
      "&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F" +
      "&ws=http%3A%2F%2F169.254.169.254%2Fblocked" +
      "&xs=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2Fbig-buck-bunny.torrent" +
      "&custom_ignored=1";
    const resolved = await app.inject({
      method: "POST",
      url: "/api/videos/torrent/resolve?limit=1",
      payload: { magnet: bigBuckBunny },
    });
    assert.equal(resolved.statusCode, 200, resolved.body);
    assert.equal(receivedMagnets[0]?.includes("custom_ignored"), false);
    assert.equal(receivedMagnets[0]?.includes("169.254.169.254"), false);
    assert.equal(receivedMagnets[0]?.includes("tracker.opentrackr.org"), true);

    const metadata = resolved.json<{
      resolutionId: string;
      files: { data: { index: number }[]; meta: { total: number } };
    }>();
    assert.equal(metadata.files.meta.total, 2);
    assert.equal(metadata.files.data.length, 1);

    const second = await app.inject(
      `/api/videos/torrent/resolutions/${metadata.resolutionId}/files?page=2&limit=1`,
    );
    assert.equal(second.statusCode, 200);
    assert.equal(second.json<{ data: { index: number }[] }>().data[0]?.index, 4);

    const queued = await app.inject({
      method: "POST",
      url: "/api/videos/queue",
      payload: {
        provider: "torrent",
        resolutionId: metadata.resolutionId,
        fileIndex: 4,
        title: "Custom title",
        description: "Preserved draft",
      },
    });
    assert.equal(queued.statusCode, 200, queued.body);
    assert.equal(opened, 0);
    assert.equal(queued.body.includes("magnet:"), false);

    const queue = await app.inject("/api/videos/queue");
    assert.equal(queue.statusCode, 200);
    assert.equal(
      queue.json<{ data: { video: { provider: string; title: string } }[] }>().data[0]?.video
        .provider,
      "torrent",
    );
    assert.equal(
      queue.json<{ data: { video: { title: string } }[] }>().data[0]?.video.title,
      "Custom title",
    );

    const youtubeSearch = await app.inject("/api/videos/search?provider=youtube&q=regression");
    assert.equal(youtubeSearch.statusCode, 200);

    const invalid = await app.inject({
      method: "POST",
      url: "/api/videos/queue",
      payload: { provider: "torrent", resolutionId: metadata.resolutionId, fileIndex: 999 },
    });
    assert.equal(invalid.statusCode, 400);
    settings.torrentEnabled = false;
    assert.equal(
      (
        await app.inject({
          method: "POST",
          url: "/api/videos/torrent/resolve",
          payload: { magnet: `magnet:?xt=urn:btih:${hash}` },
        })
      ).statusCode,
      503,
    );
  } finally {
    await app.close();
  }
});
