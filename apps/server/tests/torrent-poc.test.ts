import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import type { TorrentMetrics } from "@soundbot/shared";
import Database from "better-sqlite3";
import WebTorrent, { type Torrent } from "webtorrent";

import { TORRENT_LIMITS } from "../src/config/constants/torrent.constants.js";
import { settings } from "../src/config/settings.js";
import { runMediaTool } from "../src/modules/video/providers/local-video-provider.js";
import { VideoCollectionsRepository } from "../src/modules/video/repositories/video-collections-repository.js";
import { VideoRtpSource } from "../src/modules/video/services/video-rtp-source.js";
import { TorrentEngine } from "../src/modules/video/torrent/engine.js";
import { TorrentVideoProvider } from "../src/modules/video/torrent/provider.js";
import { type ClientFactory, destroyClient } from "../src/modules/video/torrent/sdk.js";
import { TorrentSourceRepository } from "../src/modules/video/torrent/source-repository.js";
import { PaginationHandler } from "../src/shared/pagination-handler.js";

void test(
  "PoC: controlled swarm resolves magnet, ranges MP4 with tail index and evicts bounded chunks",
  { timeout: 30000 },
  async (context) => {
    const dir = mkdtempSync(join(tmpdir(), "soundbot-torrent-poc-"));
    const input = join(dir, "authorized.mp4");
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
      "4",
      "-c:v",
      "mpeg4",
      "-c:a",
      "aac",
      input,
    ]);

    // Insert a large FREE atom before MOOV; media offsets remain unchanged, MOOV stays at the end.
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Generated fixture in a private mkdtemp directory.
    const original = readFileSync(input);
    let moov = 0;

    while (moov < original.length && original.toString("ascii", moov + 4, moov + 8) !== "moov")
      moov += original.readUInt32BE(moov);

    const free = Buffer.alloc(4 * 1024 ** 2);
    free.writeUInt32BE(free.length);
    free.write("free", 4);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Generated authorized MP4 fixture, never user data.
    writeFileSync(
      input,
      Buffer.concat([original.subarray(0, moov), free, original.subarray(moov)]),
    );

    const other = join(dir, "unselected.txt");
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Generated non-video fixture used to verify selective downloads.
    writeFileSync(other, Buffer.alloc(1024 ** 2, 42));

    const seed = new WebTorrent({
      dht: false,
      tracker: false,
      lsd: false,
      utPex: false,
      natUpnp: false,
      natPmp: false,
      utp: false,
      webSeeds: false,
    });
    seed.on("error", () => {});

    const torrent = await new Promise<Torrent>((resolve, reject) => {
      seed.once("error", reject);
      seed.seed(
        [input, other],
        { name: "Authorized PoC", announce: [], pieceLength: 16384 },
        resolve,
      );
    });
    const factory: ClientFactory = async (magnet) => {
      const client = new WebTorrent({
        dht: false,
        tracker: false,
        lsd: false,
        utPex: false,
        natUpnp: false,
        natPmp: false,
        utp: false,
        webSeeds: false,
      });
      client.on("torrent", (active) => active.addPeer(`127.0.0.1:${seed.torrentPort}`));
      // Add the controlled peer before metadata exists (the torrent event is ready-only).
      client.on("add", (active) =>
        active.on("infoHash", () => active.addPeer(`127.0.0.1:${seed.torrentPort}`)),
      );

      return { client, magnet };
    };

    const engine = new TorrentEngine(factory, {
      ...TORRENT_LIMITS,
      cacheBytes: 128 * 1024,
      windowBytes: 64 * 1024,
      metadataTimeoutMs: 10000,
      stalledTimeoutMs: 5000,
    });
    let session: Awaited<ReturnType<TorrentEngine["open"]>> | undefined;
    try {
      const metadata = await engine.metadata(`magnet:?xt=urn:btih:${torrent.infoHash}`);
      assert.equal(metadata.files.length, 1);

      const selected = metadata.files[0]!;
      session = await engine.open(`magnet:?xt=urn:btih:${torrent.infoHash}`, selected.index, {
        path: selected.path,
        sizeBytes: selected.sizeBytes,
      });

      const probe = JSON.parse(
        await runMediaTool("ffprobe", [
          "-v",
          "error",
          "-protocol_whitelist",
          "http,tcp",
          "-format_whitelist",
          "mov,matroska,webm,avi",
          "-show_entries",
          "format=duration:stream=codec_type",
          "-of",
          "json",
          session.url,
        ]),
      ) as { format: { duration: string }; streams: { codec_type: string }[] };
      assert.ok(Number(probe.format.duration) > 3);
      assert.ok(probe.streams.some((stream) => stream.codec_type === "video"));
      assert.ok(
        session.torrent.received < selected.sizeBytes / 2,
        "MP4 probe must not download the whole file",
      );

      const processed = await runMediaTool("ffmpeg", [
        "-v",
        "error",
        "-protocol_whitelist",
        "http,tcp",
        "-format_whitelist",
        "mov,matroska,webm,avi",
        "-ss",
        "1",
        "-i",
        session.url,
        "-t",
        "1",
        "-progress",
        "pipe:1",
        "-f",
        "null",
        "-",
      ]);
      assert.ok(/frame=[1-9]/.test(processed), "FFmpeg must decode actual video progressively");

      for (const start of [0, 1024 ** 2, 2 * 1024 ** 2, 0]) {
        const response = await fetch(session.url, {
          headers: { Range: `bytes=${start}-${start + 16383}` },
        });
        assert.equal(response.status, 206);
        assert.equal((await response.arrayBuffer()).byteLength, 16384);
      }

      assert.ok(session.cache.peakBytes <= 128 * 1024);
      assert.ok(session.cache.evictions > 0);
      assert.ok(
        session.torrent.received < selected.sizeBytes,
        "Range/seek must remain progressive",
      );

      context.diagnostic(
        JSON.stringify({
          peakCacheBytes: session.cache.peakBytes,
          receivedBytes: session.torrent.received,
          fileBytes: selected.sizeBytes,
          rssBytes: process.memoryUsage().rss,
          architecture: process.arch,
        }),
      );

      const suffix = await fetch(session.url, { headers: { Range: "bytes=-100" } });
      assert.equal((await suffix.arrayBuffer()).byteLength, 100);
      assert.equal((await fetch(session.url + "wrong")).status, 404);
      assert.equal(
        (await fetch(session.url, { headers: { Range: "bytes=999999999-" } })).status,
        416,
      );
      await session.close();
      session = undefined;
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Backend-owned temp root checked for clean teardown.
      assert.equal(readdirSync(TORRENT_LIMITS.root).length, 0);
    } finally {
      await session?.close();
      await destroyClient(seed);
    }
  },
);

void test(
  "Real E2E: authorized torrent resolves metadata, enqueues, buffers, streams RTP, seeks and cleans up",
  { timeout: 30000 },
  async () => {
    const dir = mkdtempSync(join(tmpdir(), "soundbot-torrent-e2e-"));
    const input = join(dir, "authorized-stream.mp4");
    execFileSync("ffmpeg", [
      "-v",
      "error",
      "-f",
      "lavfi",
      "-i",
      "testsrc=size=160x120:rate=15",
      "-f",
      "lavfi",
      "-i",
      "sine=frequency=440",
      "-t",
      "4",
      "-c:v",
      "mpeg4",
      "-c:a",
      "aac",
      "-movflags",
      "+faststart",
      input,
    ]);

    const seed = new WebTorrent({
      dht: false,
      tracker: false,
      lsd: false,
      utPex: false,
      natUpnp: false,
      natPmp: false,
      utp: false,
      webSeeds: false,
    });
    seed.on("error", () => {});

    const seeded = await new Promise<Torrent>((resolve, reject) => {
      seed.once("error", reject);
      seed.seed(
        input,
        { name: "authorized-stream.mp4", announce: [], pieceLength: 16384 },
        resolve,
      );
    });

    const db = new Database(":memory:");

    for (const migration of [
      "001_initial.sql",
      "002_music.sql",
      "003_music_history_requests.sql",
      "004_video_library.sql",
      "005_video_collections.sql",
      "006_history.sql",
      "007_torrent_sources.sql",
      "008_unified_queue.sql",
    ]) {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migrations in an isolated in-memory test DB.
      db.exec(readFileSync(new URL(`../migrations/${migration}`, import.meta.url), "utf8"));
    }

    const factory: ClientFactory = async (magnet) => {
      const client = new WebTorrent({
        dht: false,
        tracker: false,
        lsd: false,
        utPex: false,
        natUpnp: false,
        natPmp: false,
        utp: false,
        webSeeds: false,
      });
      client.on("torrent", (active) => active.addPeer(`127.0.0.1:${seed.torrentPort}`));
      client.on("add", (active) =>
        active.on("infoHash", () => active.addPeer(`127.0.0.1:${seed.torrentPort}`)),
      );

      return { client, magnet };
    };

    const previousEnabled = settings.torrentEnabled;
    settings.torrentEnabled = true;

    const engine = new TorrentEngine(factory, {
      ...TORRENT_LIMITS,
      cacheBytes: 256 * 1024,
      windowBytes: 128 * 1024,
      initialSeconds: 1,
      aheadSeconds: 2,
      metadataTimeoutMs: 10000,
      stalledTimeoutMs: 5000,
    });
    const provider = new TorrentVideoProvider(new TorrentSourceRepository(db), engine);
    const collections = new VideoCollectionsRepository(db);
    const abort = new AbortController();

    try {
      // 1. Real metadata resolution through WebTorrent swarm.
      const resolved = await provider.metadata(
        `magnet:?xt=urn:btih:${seeded.infoHash}&dn=Authorized+Stream&xl=${seeded.length}&unknown=ignored`,
        new PaginationHandler({}),
        abort.signal,
      );
      assert.equal(resolved.files.meta.total, 1);

      const file = resolved.files.data[0]!;

      // 2. Enqueue metadata only (no local video library record created).
      const item = provider.item({
        resolutionId: resolved.resolutionId,
        fileIndex: file.index,
        title: "Authorized E2E Video",
      });
      collections.add(item, { requestedBy: "admin", source: "web" });
      assert.equal(collections.entries().length, 1);
      assert.equal(
        (db.prepare("SELECT COUNT(*) total FROM videos").get() as { total: number }).total,
        0,
        "Torrent videos must never be added to the permanent local video library",
      );

      // 3. Open real session (real FFprobe + warm initial buffer + live metrics).
      const observedMetrics: TorrentMetrics[] = [];
      const opened = await provider.open(item.id, abort.signal, (value) =>
        observedMetrics.push(value),
      );
      assert.ok(opened.video.duration > 3);
      assert.equal(opened.source.internal, true);
      assert.equal(opened.source.hasAudio, true);

      // 4. Stream real VP8 video + Opus audio RTP packets from the torrent HTTP source.
      const streamAndCount = async (position: number) => {
        let videoPackets = 0;
        let audioPackets = 0;
        const rtp = new VideoRtpSource(
          (kind) => {
            if (kind === "video") videoPackets++;
            else audioPackets++;
          },
          () => {},
        );
        try {
          await rtp.start(opened.source.path, opened.video.duration, {
            media: opened.source,
            position,
            volume: 50,
          });

          const deadline = Date.now() + 8000;

          while ((videoPackets < 3 || audioPackets < 3) && Date.now() < deadline)
            await new Promise((resolve) => setTimeout(resolve, 50));

          return { videoPackets, audioPackets };
        } finally {
          rtp.close();
        }
      };

      const initial = await streamAndCount(0);
      assert.ok(initial.videoPackets >= 3, "Initial playback must produce VP8 RTP video packets");
      assert.ok(initial.audioPackets >= 3, "Initial playback must produce Opus RTP audio packets");

      // 5. Real seek to position 2s over HTTP Range requests.
      const sought = await streamAndCount(2);
      assert.ok(sought.videoPackets >= 3, "Seek playback must produce VP8 RTP video packets");
      assert.ok(sought.audioPackets >= 3, "Seek playback must produce Opus RTP audio packets");
      assert.ok(opened.session.cache.peakBytes <= 256 * 1024);

      // 6. Record in history, close first session, then replay from history entry.
      const historyId = collections.start(opened.video, { requestedBy: "admin", source: "web" });
      collections.finish(historyId, "stopped");
      await provider.close();
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Backend-owned temp root checked for clean teardown.
      assert.equal(readdirSync(TORRENT_LIMITS.root).length, 0);

      const historyEntry = collections.history(new PaginationHandler({})).data[0];
      assert.equal(historyEntry?.video.provider, "torrent");
      assert.equal(historyEntry?.video.id, item.id);

      const resolvedFromHistory = provider.get(historyEntry!.video.id);
      assert.equal(resolvedFromHistory.id, item.id);

      const replayed = await provider.open(resolvedFromHistory.id, abort.signal);
      assert.ok(replayed.video.duration > 3);

      const replayPackets = await (async () => {
        let videoPackets = 0;
        const rtp = new VideoRtpSource(
          (kind) => {
            if (kind === "video") videoPackets++;
          },
          () => {},
        );
        try {
          await rtp.start(replayed.source.path, replayed.video.duration, {
            media: replayed.source,
            position: 0,
            volume: 50,
          });

          const deadline = Date.now() + 8000;

          while (videoPackets < 3 && Date.now() < deadline)
            await new Promise((resolve) => setTimeout(resolve, 50));

          return videoPackets;
        } finally {
          rtp.close();
        }
      })();
      assert.ok(replayPackets >= 3, "Replaying torrent from history must stream VP8 RTP packets");

      // 7. Final teardown cleans up temporary session directory completely.
      await provider.close();
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Backend-owned temp root checked for clean teardown.
      assert.equal(readdirSync(TORRENT_LIMITS.root).length, 0);
    } finally {
      abort.abort();
      await provider.close();
      await destroyClient(seed);
      settings.torrentEnabled = previousEnabled;
      db.close();
    }
  },
);
