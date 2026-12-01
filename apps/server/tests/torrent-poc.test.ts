import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import WebTorrent, { type Torrent } from "webtorrent";

import { TORRENT_LIMITS } from "../src/config/constants/torrent.constants.js";
import { runMediaTool } from "../src/modules/video/providers/local-video-provider.js";
import { TorrentEngine } from "../src/modules/video/torrent/engine.js";
import { type ClientFactory, destroyClient } from "../src/modules/video/torrent/sdk.js";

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
