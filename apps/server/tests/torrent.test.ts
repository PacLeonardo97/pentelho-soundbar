import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import type { lookup as Lookup } from "node:dns/promises";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import Database from "better-sqlite3";

import { settings } from "../src/config/settings.js";
import { BoundedChunkStore } from "../src/modules/video/torrent/chunk-store.js";
import { TorrentVideoProvider } from "../src/modules/video/torrent/provider.js";
import { TorrentRegistry } from "../src/modules/video/torrent/registry.js";
import {
  publicAddress,
  safeVideoFile,
  trackerMagnet,
  validateMagnet,
} from "../src/modules/video/torrent/security.js";
import { parseRange } from "../src/modules/video/torrent/session.js";
import { TorrentSourceRepository } from "../src/modules/video/torrent/source-repository.js";
import { PaginationHandler } from "../src/shared/pagination-handler.js";

const hash = "a".repeat(40);
const magnet = `magnet:?xt=urn:btih:${hash}&tr=${encodeURIComponent("udp://tracker.example.org:6969/announce")}`;
void test("magnet validation rejects metadata URLs, credentials, private trackers and invalid hashes", () => {
  assert.equal(validateMagnet(magnet).infoHash, hash);

  for (const invalid of [
    "https://example.org/video",
    "magnet:?xt=urn:btih:no",
    magnet + "&xs=https://example.org/meta",
    magnet + "&ws=http://169.254.169.254/",
    magnet + "&x.pe=127.0.0.1:80",
    `magnet:?xt=urn:btih:${hash}&xt=urn:btih:${hash}`,
    `magnet:?xt=urn:btih:${hash}&tr=udp://127.0.0.1:80`,
    `magnet:?xt=urn:btih:${hash}&tr=https://user:secret@example.org/announce`,
  ])
    assert.throws(() => validateMagnet(invalid));

  for (const ip of [
    "127.0.0.1",
    "10.0.0.1",
    "172.16.0.1",
    "192.168.1.1",
    "169.254.169.254",
    "100.64.0.1",
    "::1",
    "fc00::1",
    "fe80::1",
    "::ffff:127.0.0.1",
    "2001:db8::1",
  ])
    assert.equal(publicAddress(ip), false, ip);
  assert.equal(publicAddress("8.8.8.8"), true);
  assert.equal(publicAddress("2606:4700:4700::1111"), true);
});
void test("public UDP tracker DNS is pinned; private/rebinding answers are rejected", async () => {
  const resolver: typeof Lookup = Object.assign(
    async () => [{ address: "8.8.8.8", family: 4 }],
    {},
  ) as typeof Lookup;
  assert.ok(
    (await trackerMagnet(magnet, resolver)).includes(
      encodeURIComponent("udp://8.8.8.8:6969/announce"),
    ),
  );

  const privateResolver = (async () => [
    { address: "127.0.0.1", family: 4 },
  ]) as unknown as typeof resolver;
  await assert.rejects(trackerMagnet(magnet, privateResolver), /privado/);
  await assert.rejects(trackerMagnet(`magnet:?xt=urn:btih:${hash}`), /UDP/);
});
void test("file selection and HTTP ranges reject traversal, executables and invalid offsets", () => {
  for (const name of [
    "../video.mp4",
    "/etc/video.mp4",
    "a/../../v.mkv",
    "C:\\video.mp4",
    "video.exe",
    "video.mp4\0.exe",
  ])
    assert.equal(safeVideoFile(name), false);
  assert.equal(safeVideoFile("folder/video.mkv"), true);
  assert.deepEqual(parseRange("bytes=10-19", 100), { start: 10, end: 19 });
  assert.deepEqual(parseRange("bytes=-20", 100), { start: 80, end: 99 });
  assert.deepEqual(parseRange("bytes=90-999", 100), { start: 90, end: 99 });

  for (const range of [
    "bytes=100-",
    "bytes=4-3",
    "bytes=1-2,4-6",
    "bytes=-0",
    "bytes=-",
    "items=1-2",
    "bytes=9007199254740992-",
  ])
    assert.equal(parseRange(range, 100), null);
});
void test("LRU cache is bounded, discards old chunks, rerequests after eviction and releases memory", async () => {
  const evicted: number[] = [];
  const store = new BoundedChunkStore(4, {
    length: 100,
    limitBytes: 8,
    onEvict: (index) => evicted.push(index),
  });
  const put = (index: number, value: number) =>
    new Promise<void>((resolve, reject) =>
      store.put(index, Buffer.alloc(4, value), (error) => (error ? reject(error) : resolve())),
    );
  const get = (index: number) =>
    new Promise<Buffer>((resolve, reject) =>
      store.get(index, {}, (error, data) => (error ? reject(error) : resolve(data!))),
    );
  await put(0, 1);
  await put(1, 2);
  await get(0);
  await put(2, 3);
  assert.deepEqual(evicted, [1]);
  assert.equal(store.bytes, 8);
  await assert.rejects(get(1), /disponível/);
  await put(1, 2);
  assert.equal((await get(1))[0], 2);
  assert.equal(store.peakBytes, 8);
  await new Promise<void>((resolve) => store.destroy(() => resolve()));
  assert.equal(store.bytes, 0);
  await assert.rejects(get(1));
});
void test("torrent references contain only selected metadata and preserve independent queue titles", async () => {
  const db = new Database(":memory:");
  db.exec(
    "CREATE TABLE video_history(id TEXT,video_json TEXT,status TEXT,error TEXT,requested_name TEXT,requested_by TEXT,source TEXT,command_name TEXT);CREATE TABLE history_entries(reference TEXT,status TEXT,error_message TEXT,metadata_json TEXT,requested_name TEXT)",
  );
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed test migration URL in the repository.
  db.exec(readFileSync(new URL("../migrations/007_torrent_sources.sql", import.meta.url), "utf8"));

  const previous = settings.torrentEnabled;
  settings.torrentEnabled = true;
  try {
    const repository = new TorrentSourceRepository(db);
    const engine = {
      metadata: async () => ({
        name: "Authorized",
        infoHash: hash,
        totalBytes: 1000,
        peers: 2,
        files: [{ index: 3, name: "movie.mp4", path: "folder/movie.mp4", sizeBytes: 900 }],
      }),
      open: async () => {
        throw new Error("No network session should start while enqueuing");
      },
    };
    const provider = new TorrentVideoProvider(repository, engine);
    const resolved = await provider.metadata(magnet, new PaginationHandler({}));
    assert.equal(resolved.files.meta.total, 1);
    assert.throws(
      () => provider.item({ resolutionId: resolved.resolutionId, fileIndex: 0 }),
      /arquivo/,
    );

    const first = provider.item({
      resolutionId: resolved.resolutionId,
      fileIndex: 3,
      title: "First",
    });
    const second = provider.item({
      resolutionId: resolved.resolutionId,
      fileIndex: 3,
      title: "Second",
    });
    assert.notEqual(first.id, second.id);
    assert.equal(provider.get(first.id).title, "First");
    assert.equal(first.provider, "torrent");
    assert.equal(JSON.stringify(first).includes("magnet:"), false);
    assert.equal(repository.get(first.id)?.magnet, validateMagnet(magnet).magnet);
    assert.equal(
      provider.files(resolved.resolutionId, new PaginationHandler({ page: "99" })).meta.total,
      1,
    );
    assert.equal(
      provider.files(resolved.resolutionId, new PaginationHandler({ page: "99" })).data.length,
      0,
    );
    assert.throws(() => provider.get(randomUUID()), { statusCode: 404 });
    settings.torrentEnabled = false;
    await assert.rejects(provider.metadata(magnet, new PaginationHandler({})), { statusCode: 503 });
  } finally {
    settings.torrentEnabled = previous;
    db.close();
  }
});
void test("restart cleanup removes dead marked sessions, preserves live sessions and rejects symlink roots", async () => {
  const root = join(mkdtempSync(join(tmpdir(), "soundbot-torrent-cleanup-")), "torrents");
  const registry = new TorrentRegistry(root);
  const live = await registry.create();
  const abandoned = join(root, `session-${randomUUID()}`);
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Generated fixture under a private test root.
  mkdirSync(abandoned);
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed marker name in a private test fixture.
  writeFileSync(
    join(abandoned, "owner.json"),
    JSON.stringify({ owner: "soundbot-torrent-v1", pid: 2147483647 }),
  );
  await registry.cleanup();
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Generated abandoned test directory.
  assert.equal(existsSync(abandoned), false);
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Private test root, not an application library path.
  assert.equal(readdirSync(root).length, 1);
  await live.close();
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Private test root created above.
  assert.equal(readdirSync(root).length, 0);

  const symlink = join(root, "link");
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Symlink stays inside an isolated test directory.
  symlinkSync(root, symlink);
  await assert.rejects(new TorrentRegistry(symlink).create(), /inseguro/);
});

void test("metadata limits reject excessive files, oversized pieces and unsafe lengths before allocation", async () => {
  const { validateTorrentMetadata } = await import("../src/modules/video/torrent/metadata.js");
  const base = {
    infoHash: hash,
    announce: [],
    name: "Authorized",
    pieceLength: 16384,
    length: 1024,
    files: [{ name: "video.mp4", path: "video.mp4", length: 1024, offset: 0 }],
    pieces: ["0".repeat(40)],
  };
  assert.equal(validateTorrentMetadata(base, hash, 128 * 1024).infoHash, hash);

  for (const value of [
    { ...base, pieceLength: 1024 ** 3 },
    { ...base, length: -1 },
    { ...base, files: Array.from({ length: 1001 }, () => base.files[0]!) },
    { ...base, files: [{ ...base.files[0]!, length: Number.MAX_SAFE_INTEGER + 1 }] },
    { ...base, files: [{ ...base.files[0]!, path: "../video.mp4" }] },
  ])
    assert.throws(() => validateTorrentMetadata(value, hash, 128 * 1024));
});
