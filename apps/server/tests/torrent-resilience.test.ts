import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import type { TorrentMetrics } from "@soundbot/shared";
import Database from "better-sqlite3";
import Fastify from "fastify";
import type { TorrentFile } from "webtorrent";

import { TORRENT_LIMITS } from "../src/config/constants/torrent.constants.js";
import { settings } from "../src/config/settings.js";
import { registerVideoModule } from "../src/modules/video/index.js";
import { YouTubeVideoProvider } from "../src/modules/video/providers/youtube-video-provider.js";
import { BoundedChunkStore } from "../src/modules/video/torrent/chunk-store.js";
import { TorrentEngine } from "../src/modules/video/torrent/engine.js";
import { TorrentVideoProvider } from "../src/modules/video/torrent/provider.js";
import type { Client, Torrent } from "../src/modules/video/torrent/sdk.js";
import { torrentError } from "../src/modules/video/torrent/security.js";
import { TorrentSession } from "../src/modules/video/torrent/session.js";
import { TorrentSourceRepository } from "../src/modules/video/torrent/source-repository.js";

process.env.DATA_PATH = mkdtempSync(join(tmpdir(), "soundbot-torrent-resilience-"));

const { db } = await import("../src/core.js");

void test("registration accepts valid trackerless magnets with 0 peers / incomplete metadata without starting downloads and rejects structurally invalid magnets", async () => {
  const app = Fastify();
  settings.torrentEnabled = true;

  let opened = 0;
  const unavailableEngine = {
    metadata: async () => {
      throw torrentError("Nenhum peer encontrado para este torrent", 504);
    },
    open: async () => {
      opened++;
      throw new Error("Queue must not download torrents eagerly");
    },
  };
  const torrent = new TorrentVideoProvider(new TorrentSourceRepository(db), unavailableEngine);
  const youtube = new YouTubeVideoProvider(async () => ({
    id: "abcdefghijk",
    title: "YT ok",
    duration: 30,
  }));
  await registerVideoModule(app, db, () => {}, youtube, torrent);

  try {
    // 1. Structurally invalid magnet is still rejected with HTTP 400
    const bad = await app.inject({
      method: "POST",
      url: "/api/videos/torrent/resolve",
      payload: { magnet: "magnet:?xt=urn:btih:not-a-valid-hash" },
    });
    assert.equal(bad.statusCode, 400);

    // 2. Valid trackerless magnet with 0 peers & no metadata succeeds as declared-only
    const magnetA = `magnet:?xt=urn:btih:${"a".repeat(40)}&dn=Filme+Sem+Peers&xl=1048576`;
    const resA = await app.inject({
      method: "POST",
      url: "/api/videos/torrent/resolve",
      payload: { magnet: magnetA },
    });
    assert.equal(resA.statusCode, 200, resA.body);

    const metaA = resA.json<{
      resolutionId: string;
      infoHash: string;
      name: string;
      totalBytes: number;
      peers: number;
      metadataStatus: string;
      declaredOnly: boolean;
      files: { data: unknown[]; meta: { total: number } };
    }>();
    assert.equal(metaA.infoHash, "a".repeat(40));
    assert.equal(metaA.name, "Filme Sem Peers");
    assert.equal(metaA.totalBytes, 1048576);
    assert.equal(metaA.peers, 0);
    assert.equal(metaA.metadataStatus, "declared");
    assert.equal(metaA.declaredOnly, true);
    assert.equal(metaA.files.meta.total, 0);

    // 3. Valid magnet with only info hash (unknown name & unknown size) succeeds without inventing fields
    const magnetB = `magnet:?xt=urn:btih:${"b".repeat(40)}`;
    const resB = await app.inject({
      method: "POST",
      url: "/api/videos/torrent/resolve",
      payload: { magnet: magnetB },
    });
    assert.equal(resB.statusCode, 200, resB.body);

    const metaB = resB.json<{
      resolutionId: string;
      name: string;
      totalBytes: number;
      declaredOnly: boolean;
    }>();
    assert.equal(metaB.name, "b".repeat(40));
    assert.equal(metaB.totalBytes, 0);
    assert.equal(metaB.declaredOnly, true);

    // 4. Register multiple torrents without starting eager downloads
    const qA = await app.inject({
      method: "POST",
      url: "/api/videos/queue",
      payload: { provider: "torrent", resolutionId: metaA.resolutionId, fileIndex: -1 },
    });
    assert.equal(qA.statusCode, 200, qA.body);

    const qB = await app.inject({
      method: "POST",
      url: "/api/videos/queue",
      payload: { provider: "torrent", resolutionId: metaB.resolutionId },
    });
    assert.equal(qB.statusCode, 200, qB.body);
    assert.equal(opened, 0, "Registering multiple torrents must never start eager downloads");
  } finally {
    await app.close();
  }
});

void test("TorrentSession continues playing from buffer at 0 speed / 0 peers, triggers non-fatal recovery on inactivity, and resumes when piece arrives", async () => {
  const pieceLength = 1024;
  const totalLength = 2048;
  const cache = new BoundedChunkStore(pieceLength, { length: totalLength, limitBytes: 8192 });
  // Pre-populate piece 0 in buffer, leave piece 1 missing to test buffer exhaustion + recovery.
  await new Promise<void>((resolve, reject) =>
    cache.put(0, Buffer.alloc(pieceLength, 0x41), (err) => (err ? reject(err) : resolve())),
  );

  let dhtLookups = 0;
  let trackerUpdates = 0;
  let dhtAnnounces = 0;

  const fakeTorrent = Object.assign(new EventEmitter(), {
    infoHash: "e".repeat(40),
    destroyed: false,
    pieceLength,
    pieces: [null, null],
    numPeers: 0,
    downloadSpeed: 0,
    received: pieceLength,
    store: cache,
    discovery: {
      dhtAnnounce: () => {
        dhtAnnounces++;
      },
      tracker: {
        update: () => {
          trackerUpdates++;
        },
      },
    },
    deselect: () => {},
    select: () => {},
    critical: () => {},
  }) as unknown as Torrent;

  const fakeClient = {
    destroyed: false,
    dht: {
      lookup: () => {
        dhtLookups++;
      },
    },
    destroy: (cb?: () => void) => cb?.(),
  } as unknown as Client;

  const fakeFile = {
    name: "video.mp4",
    path: "video.mp4",
    offset: 0,
    length: totalLength,
  } as unknown as TorrentFile;

  const session = new TorrentSession(
    fakeClient,
    fakeTorrent,
    cache,
    fakeFile,
    {
      windowBytes: 4096,
      initialSeconds: 1,
      aheadSeconds: 2,
      stalledTimeoutMs: 5_000,
      inactivityWatchdogMs: 120,
      recoveryBackoffMs: [120, 120],
    },
    undefined,
    async () => {},
  );

  await session.listen();

  const observedStates: string[] = [];
  session.observe((m: TorrentMetrics) => observedStates.push(m.swarm));

  try {
    // 1. Speed is 0 and peers is 0, but piece 0 is in buffer -> serves cleanly and stays "connected"
    const res0 = await fetch(session.url, { headers: { Range: "bytes=0-1023" } });
    assert.equal(res0.status, 206);
    assert.equal((await res0.arrayBuffer()).byteLength, 1024);
    assert.equal(session.metrics().swarm, "connected");

    // 2. Request piece 1 (missing) -> enters waiting, triggers non-fatal recovery after watchdog,
    // then resumes automatically when piece 1 arrives without destroying torrent or client!
    const piece1Promise = fetch(session.url, { headers: { Range: "bytes=1024-2047" } });

    await new Promise((resolve) => setTimeout(resolve, 260));
    assert.equal(fakeTorrent.destroyed, false, "Inactivity watchdog must not destroy torrent");
    assert.equal(fakeClient.destroyed, false, "Inactivity watchdog must not destroy WebTorrent");
    assert.ok(dhtLookups > 0, "Watchdog must trigger DHT recovery lookup");
    assert.ok(trackerUpdates > 0, "Watchdog must trigger tracker re-announce");
    assert.ok(dhtAnnounces > 0, "Watchdog must trigger DHT re-announce");
    assert.ok(
      session.metrics().swarm === "recovering" ||
        session.metrics().swarm === "temporarily_unavailable",
      `Expected recovering/temporarily_unavailable state, got ${session.metrics().swarm}`,
    );

    // Deliver piece 1 -> reader resumes automatically and returns HTTP 206 with full bytes
    await new Promise<void>((resolve, reject) =>
      cache.put(1, Buffer.alloc(pieceLength, 0x42), (err) => (err ? reject(err) : resolve())),
    );
    fakeTorrent.emit("download", pieceLength);

    const res1 = await piece1Promise;
    assert.equal(res1.status, 206);
    assert.equal((await res1.arrayBuffer()).byteLength, 1024);
    assert.equal(session.metrics().swarm, "connected");
  } finally {
    await session.close();
  }
});

void test("TorrentEngine preparation watchdog triggers non-fatal recovery without destroying client and supports user cancellation", async () => {
  const isolatedRoot = mkdtempSync(join(tmpdir(), "soundbot-watchdog-reg-"));
  let dhtLookups = 0;

  const fakeTorrent = Object.assign(new EventEmitter(), {
    infoHash: "f".repeat(40),
    destroyed: false,
    numPeers: 0,
    downloadSpeed: 0,
    received: 0,
    discovery: { dhtAnnounce: () => {}, tracker: { update: () => {} } },
    destroy: (_opts: unknown, cb?: () => void) => cb?.(),
  }) as unknown as Torrent;

  const fakeClient = Object.assign(new EventEmitter(), {
    destroyed: false,
    utp: false,
    dht: {
      lookup: () => {
        dhtLookups++;
      },
    },
    get: async () => null,
    add: () => fakeTorrent,
    remove: (_t: unknown, _o: unknown, cb?: () => void) => cb?.(),
    destroy: (cb?: () => void) => cb?.(),
  }) as unknown as Client;

  const engine = new TorrentEngine(
    async (magnet) => ({
      client: fakeClient,
      shared: true,
      magnet,
      trackers: [],
      peers: [],
    }),
    {
      ...TORRENT_LIMITS,
      root: isolatedRoot,
      metadataTimeoutMs: 5_000,
      inactivityWatchdogMs: 100,
      recoveryBackoffMs: [100, 100],
    },
  );

  const states: string[] = [];
  const cancel = new AbortController();
  setTimeout(() => cancel.abort(), 1_250);

  await assert.rejects(
    engine.connect(`magnet:?xt=urn:btih:${"f".repeat(40)}`, cancel.signal, (m) =>
      states.push(m.swarm),
    ),
    /Resolução de metadados cancelada/,
  );
  assert.ok(dhtLookups > 0, "Preparation watchdog must trigger non-fatal DHT recovery");
  assert.ok(
    states.includes("recovering") || states.includes("temporarily_unavailable"),
    `Expected recovery state during preparation, saw: ${states.join(", ")}`,
  );
  assert.equal(fakeClient.destroyed, false, "Shared client must remain alive after cancellation");
});

void test("TorrentSourceRepository hydrates declared-only records once real file metadata is resolved", () => {
  const mem = new Database(":memory:");
  try {
    mem.exec(`CREATE TABLE torrent_sources (
      id TEXT PRIMARY KEY,
      info_hash TEXT NOT NULL,
      file_index INTEGER NOT NULL,
      magnet TEXT NOT NULL,
      file_path TEXT NOT NULL,
      file_size INTEGER NOT NULL,
      title TEXT NOT NULL,
      description TEXT NOT NULL DEFAULT '',
      created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
    )`);

    const repo = new TorrentSourceRepository(mem);
    const saved = repo.save({
      info_hash: "c".repeat(40),
      file_index: -1,
      magnet: `magnet:?xt=urn:btih:${"c".repeat(40)}`,
      file_path: "",
      file_size: 0,
      title: "c".repeat(40),
      description: "",
    });
    assert.equal(saved.file_index, -1);
    assert.equal(repo.findByInfoHash("c".repeat(40)), undefined);

    const hydrated = repo.updateResolvedFile(saved.id, {
      file_index: 2,
      file_path: "movies/authorized.mp4",
      file_size: 50_000_000,
      title: "authorized.mp4",
    });
    assert.equal(hydrated?.file_index, 2);
    assert.equal(hydrated?.file_path, "movies/authorized.mp4");
    assert.equal(hydrated?.file_size, 50_000_000);
    assert.equal(hydrated?.title, "authorized.mp4");
    assert.equal(repo.findByInfoHash("c".repeat(40))?.id, saved.id);
  } finally {
    mem.close();
  }
});
