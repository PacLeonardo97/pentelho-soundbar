import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import type { IncomingMessage, ServerResponse } from "node:http";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

import type { TorrentFile } from "webtorrent";

import { BoundedChunkStore } from "../src/modules/video/torrent/chunk-store.js";
import type { Client, Torrent } from "../src/modules/video/torrent/sdk.js";
import { TorrentSession } from "../src/modules/video/torrent/session.js";

void test("HTTP backpressure stops reading chunks and cancel releases selections", async () => {
  const cache = new BoundedChunkStore(4, { length: 32, limitBytes: 64 });

  for (let index = 0; index < 8; index++)
    await new Promise<void>((resolve) => cache.put(index, Buffer.alloc(4, index), () => resolve()));

  const selections: number[][] = [];
  const torrent = Object.assign(new EventEmitter(), {
    destroyed: false,
    pieceLength: 4,
    pieces: Array(8).fill(null),
    store: cache,
    numPeers: 1,
    downloadSpeed: 0,
    received: 32,
    deselect: () => {
      selections.length = 0;
    },
    select: (start: number, end: number) => selections.push([start, end]),
    critical: () => {},
  }) as unknown as Torrent;
  const client = { destroy: (callback: () => void) => callback() } as unknown as Client;
  const file = { offset: 0, length: 32 } as TorrentFile;
  const session = new TorrentSession(client, torrent, cache, file, {
    windowBytes: 8,
    initialSeconds: 1,
    aheadSeconds: 2,
    stalledTimeoutMs: 50,
  });
  let writes = 0;
  const response = Object.assign(new EventEmitter(), {
    headersSent: false,
    writeHead: () => {},
    write: () => {
      writes++;

      return false;
    },
    end: () => {},
  }) as unknown as ServerResponse;
  const request = {
    url: `/${Reflect.get(session, "token") as string}`,
    method: "GET",
    headers: {},
  } as IncomingMessage;
  const handle = Reflect.get(session, "request") as (
    req: IncomingMessage,
    res: ServerResponse,
  ) => Promise<void>;
  const finished = handle.call(session, request, response);
  const outcome = finished.catch((error) => error as Error);
  await delay(20);
  assert.equal(writes, 1, "Only one chunk may be written while drain is pending");
  assert.ok(selections.every(([start, end]) => end! - start! < 2));
  response.emit("close");

  const failure = await outcome;
  assert.equal(failure?.name, "AbortError");
  assert.equal(selections.length, 0);
  await session.close();
});

void test("seek prioritizes chunks at the new byte offset and reports contiguous buffer metrics", async () => {
  const cache = new BoundedChunkStore(4, { length: 64, limitBytes: 64 });
  await new Promise<void>((resolve) => cache.put(10, Buffer.alloc(4, 10), () => resolve()));
  await new Promise<void>((resolve) => cache.put(11, Buffer.alloc(4, 11), () => resolve()));

  const selections: number[][] = [];
  const criticals: number[][] = [];
  const torrent = Object.assign(new EventEmitter(), {
    destroyed: false,
    pieceLength: 4,
    pieces: Array(16).fill(null),
    store: cache,
    numPeers: 3,
    downloadSpeed: 1024,
    received: 8,
    deselect: () => {
      selections.length = 0;
    },
    select: (start: number, end: number) => selections.push([start, end]),
    critical: (start: number, end: number) => criticals.push([start, end]),
  }) as unknown as Torrent;
  const client = { destroy: (callback: () => void) => callback() } as unknown as Client;
  const file = { offset: 0, length: 64 } as TorrentFile;
  const session = await new TorrentSession(client, torrent, cache, file, {
    windowBytes: 12,
    initialSeconds: 1,
    aheadSeconds: 2,
    stalledTimeoutMs: 500,
  }).listen();
  try {
    // Request starting at piece 10 (byte 40) through piece 12 (byte 48..51); piece 12 arrives on demand.
    const request = fetch(session.url, { headers: { Range: "bytes=40-51" } });
    await delay(25);
    assert.ok(
      criticals.some(([start, end]) => start === 12 && end === 12),
      "Missing seek piece must be requested critically",
    );
    assert.equal(session.metrics().swarm, "buffering");
    assert.equal(session.metrics().bufferBytes, 0);
    assert.equal(session.metrics().cacheBytes, 8);
    cache.put(12, Buffer.alloc(4, 12), () => torrent.emit("download", 4));

    const response = await request;
    assert.equal(response.status, 206);

    const payload = Buffer.from(await response.arrayBuffer());
    assert.equal(payload.length, 12);
    assert.equal(payload[0], 10);
    assert.equal(payload[4], 11);
    assert.equal(payload[8], 12);
    assert.equal(selections.length, 0);
  } finally {
    await session.close();
  }
});

void test("missing pieces time out with clear peer diagnostics", async () => {
  const cache = new BoundedChunkStore(4, { length: 16, limitBytes: 16 });
  const torrent = Object.assign(new EventEmitter(), {
    destroyed: false,
    pieceLength: 4,
    pieces: Array(4).fill(null),
    store: cache,
    numPeers: 0,
    downloadSpeed: 0,
    received: 0,
    deselect: () => {},
    select: () => {},
    critical: () => {},
  }) as unknown as Torrent;
  const client = { destroy: (callback: () => void) => callback() } as unknown as Client;
  const file = { offset: 0, length: 16 } as TorrentFile;
  const session = new TorrentSession(client, torrent, cache, file, {
    windowBytes: 8,
    initialSeconds: 1,
    aheadSeconds: 2,
    stalledTimeoutMs: 40,
  });
  try {
    await assert.rejects(session.warm(), /Nenhum peer/);
    assert.equal(session.metrics().swarm, "waiting_peers");
  } finally {
    await session.close();
  }
});

void test("probe phase keeps piece selection tight before duration is known", async () => {
  const pieceLength = 1024 * 1024; // 1 MB pieces
  const cache = new BoundedChunkStore(pieceLength, {
    length: 64 * pieceLength,
    limitBytes: 64 * pieceLength,
  });
  await new Promise<void>((resolve) => cache.put(0, Buffer.alloc(pieceLength, 1), () => resolve()));

  const selections: number[][] = [];
  const torrent = Object.assign(new EventEmitter(), {
    destroyed: false,
    pieceLength,
    pieces: Array(64).fill(null),
    store: cache,
    numPeers: 4,
    downloadSpeed: 0,
    received: pieceLength,
    deselect: () => {},
    select: (start: number, end: number) => selections.push([start, end]),
    critical: () => {},
  }) as unknown as Torrent;
  const client = { destroy: (callback: () => void) => callback() } as unknown as Client;
  const file = { offset: 0, length: 64 * pieceLength } as TorrentFile;
  const session = await new TorrentSession(client, torrent, cache, file, {
    windowBytes: 64 * pieceLength,
    initialSeconds: 20,
    aheadSeconds: 90,
    stalledTimeoutMs: 500,
  }).listen();
  try {
    // Before duration is set (probe phase), reading bytes 0..1023 must NOT select all 64 pieces.
    const probeRes = await fetch(session.url, { headers: { Range: "bytes=0-1023" } });
    assert.equal(probeRes.status, 206);
    await probeRes.arrayBuffer();
    assert.ok(selections.length > 0);
    assert.ok(
      selections.every(([start, end]) => end! - start! + 1 <= 2),
      "Probe phase must focus peers on <= 2 pieces instead of the full 64 MB window",
    );

    // After duration is set, playback window expands for smooth streaming.
    selections.length = 0;
    session.setDuration(120);

    const playRes = await fetch(session.url, { headers: { Range: "bytes=0-1023" } });
    assert.equal(playRes.status, 206);
    await playRes.arrayBuffer();
    assert.ok(
      selections.some(([start, end]) => end! - start! + 1 > 2),
      "Playback phase must use the wider read-ahead window",
    );
  } finally {
    await session.close();
  }
});

void test("waiting for a missing piece does not churn peer selections every 100 ms", async () => {
  const cache = new BoundedChunkStore(4, { length: 16, limitBytes: 16 });
  let deselectCalls = 0;
  let criticalCalls = 0;
  const torrent = Object.assign(new EventEmitter(), {
    destroyed: false,
    pieceLength: 4,
    pieces: Array(4).fill(null),
    store: cache,
    numPeers: 2,
    downloadSpeed: 0,
    received: 0,
    deselect: () => {
      deselectCalls++;
    },
    select: () => {},
    critical: () => {
      criticalCalls++;
    },
  }) as unknown as Torrent;
  const client = { destroy: (callback: () => void) => callback() } as unknown as Client;
  const file = { offset: 0, length: 16 } as TorrentFile;
  const session = await new TorrentSession(client, torrent, cache, file, {
    windowBytes: 8,
    initialSeconds: 1,
    aheadSeconds: 2,
    stalledTimeoutMs: 1000,
  }).listen();
  try {
    const req = fetch(session.url, { headers: { Range: "bytes=0-3" } });
    await delay(260);
    // Piece 0 was selected once on request start and marked critical once (not re-selected every 100 ms).
    assert.equal(deselectCalls, 1);
    assert.equal(criticalCalls, 1);
    cache.put(0, Buffer.alloc(4, 7), () => torrent.emit("download", 4));

    const res = await req;
    assert.equal(res.status, 206);
    assert.equal((await res.arrayBuffer()).byteLength, 4);
  } finally {
    await session.close();
  }
});
