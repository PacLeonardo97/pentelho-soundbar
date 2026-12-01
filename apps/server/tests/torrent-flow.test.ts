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
