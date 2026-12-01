import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import type { lookup as Lookup } from "node:dns/promises";
import { EventEmitter } from "node:events";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import type { ClientRequest, IncomingMessage } from "node:http";
import type { request as HttpsRequest } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import Database from "better-sqlite3";

import { settings } from "../src/config/settings.js";
import { BoundedChunkStore } from "../src/modules/video/torrent/chunk-store.js";
import { TorrentVideoProvider } from "../src/modules/video/torrent/provider.js";
import { TorrentRegistry } from "../src/modules/video/torrent/registry.js";
import {
  fetchSafeMetadata,
  publicAddress,
  resolveMagnetSources,
  safeVideoFile,
  trackerMagnet,
  validateMagnet,
} from "../src/modules/video/torrent/security.js";
import { parseRange } from "../src/modules/video/torrent/session.js";
import { TorrentSourceRepository } from "../src/modules/video/torrent/source-repository.js";
import { PaginationHandler } from "../src/shared/pagination-handler.js";

const hash = "a".repeat(40);
const magnet = `magnet:?xt=urn:btih:${hash}&tr=${encodeURIComponent("udp://tracker.example.org:6969/announce")}`;
const bigBuckBunnyMagnet =
  "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F&xs=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2Fbig-buck-bunny.torrent";
const malformedTrackersMagnet =
  "magnet:?xt=urn:btih:d9d861b34ba077a28451c0bd7359b68ca19cec53&dn=Homem-AranhaUmNovoDia.2026.1080p.WEB-DL.x264.DUAL.5.1&xl=3784908073&tr=udptracker.openbittorrent.com80announce&tr=udptracker.opentrackr.org1337announce&tr=udptracker.btzoo.eu80announce";

void test("magnet validation parses official parameters, ignores unknown params and rejects invalid hashes", async () => {
  const parsed = await validateMagnet(bigBuckBunnyMagnet);
  assert.equal(parsed.infoHash, "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c");
  assert.equal(parsed.name, "Big Buck Bunny");
  assert.deepEqual(parsed.trackers, ["udp://tracker.opentrackr.org:1337"]);
  assert.deepEqual(parsed.webSeeds, ["https://webtorrent.io/torrents/"]);
  assert.deepEqual(parsed.metadataSources, [
    "https://webtorrent.io/torrents/big-buck-bunny.torrent",
  ]);
  assert.equal(parsed.discarded.length, 0);

  // Recognized optional parameters + multiple trackers + unknown params + base32 info hash.
  const full = await validateMagnet(
    `magnet:?xt=urn:btih:3WBFL3G4PSRV7MF3QEJSHW6QMW5B63I4&dn=Demo+Video&xl=123456&kt=open+source&so=0,2-3&tr=${encodeURIComponent("udp://tracker1.example.org:6969/announce")}&tr=${encodeURIComponent("udp://tracker2.example.org:1337")}&as=${encodeURIComponent("https://cdn.example.org/file.mp4")}&x.pe=8.8.8.8:6881&foo=bar&utm_source=ignored`,
  );
  assert.equal(full.infoHash, "dd8255ecdc7ca35fb0bb811323dbd065ba1f6d1c");
  assert.equal(full.name, "Demo Video");
  assert.equal(full.exactLength, 123456);
  assert.deepEqual(full.keywords, ["open", "source"]);
  assert.deepEqual(full.selectOnly, [0, 2, 3]);
  assert.equal(full.trackers.length, 2);
  assert.deepEqual(full.webSeeds, ["https://cdn.example.org/file.mp4"]);
  assert.deepEqual(full.peerAddresses, ["8.8.8.8:6881"]);
  assert.equal(full.magnet.includes("foo="), false);
  assert.equal(full.magnet.includes("utm_source="), false);

  for (const invalid of [
    "",
    "https://example.org/video",
    "stream-magnet:?xt=urn:btih:" + hash,
    "magnet:?xt=urn:btih:no",
    `magnet:?xt=urn:btih:${hash}&xt=urn:btih:${"b".repeat(40)}`,
  ])
    await assert.rejects(validateMagnet(invalid));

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

void test("unsafe external sources are discarded individually while valid sources succeed", async () => {
  const resolver = (async (hostname: string) => {
    if (hostname === "rebind.example.org")
      return [
        { address: "8.8.8.8", family: 4 },
        { address: "127.0.0.1", family: 4 },
      ];
    if (hostname === "internal.example.org") return [{ address: "10.0.0.5", family: 4 }];

    return [{ address: "93.184.216.34", family: 4 }];
  }) as unknown as typeof Lookup;

  const mixed =
    `magnet:?xt=urn:btih:${hash}&dn=Safe+Fallback` +
    `&tr=${encodeURIComponent("udp://127.0.0.1:80/announce")}` +
    `&tr=${encodeURIComponent("https://user:secret@example.org/announce")}` +
    `&tr=${encodeURIComponent("udp://rebind.example.org:6969/announce")}` +
    `&tr=${encodeURIComponent("udp://tracker.example.org:6969/announce")}` +
    `&ws=${encodeURIComponent("http://169.254.169.254/latest/meta-data/")}` +
    `&ws=${encodeURIComponent("https://webtorrent.io/torrents/")}` +
    `&xs=${encodeURIComponent("https://127.0.0.1/private.torrent")}` +
    `&xs=${encodeURIComponent("https://internal.example.org/rebind.torrent")}` +
    `&xs=${encodeURIComponent("https://webtorrent.io/torrents/big-buck-bunny.torrent")}` +
    `&x.pe=127.0.0.1:6881&x.pe=localhost:6881&x.pe=8.8.8.8:6881` +
    `&unknown_param=should_not_forward`;

  const resolved = await resolveMagnetSources(mixed, resolver);
  assert.deepEqual(resolved.trackers, ["udp://93.184.216.34:6969/announce"]);
  assert.deepEqual(resolved.peers, ["8.8.8.8:6881"]);
  assert.deepEqual(resolved.webSeeds, ["https://webtorrent.io/torrents/"]);
  assert.equal(resolved.metadataSources.length, 1);
  assert.equal(resolved.metadataSources[0]?.address, "93.184.216.34");
  assert.ok(resolved.discarded.some((item) => item.param === "tr" && item.reason === "blocked"));
  assert.ok(resolved.discarded.some((item) => item.param === "ws" && item.reason === "blocked"));
  assert.ok(resolved.discarded.some((item) => item.param === "xs" && item.reason === "blocked"));
  assert.ok(resolved.discarded.some((item) => item.param === "x.pe" && item.reason === "blocked"));
  assert.equal(resolved.magnet.includes("127.0.0.1"), false);
  assert.equal(resolved.magnet.includes("169.254.169.254"), false);
  assert.equal(resolved.magnet.includes("unknown_param"), false);
  assert.equal(resolved.magnet.includes("ws="), false);
  assert.equal(resolved.magnet.includes("xs="), false);
});

void test("public UDP tracker DNS is pinned; blocked-only or source-less magnets return specific errors", async () => {
  const resolver: typeof Lookup = Object.assign(
    async () => [{ address: "8.8.8.8", family: 4 }],
    {},
  ) as typeof Lookup;
  assert.ok(
    (await trackerMagnet(magnet, resolver)).includes(
      encodeURIComponent("udp://8.8.8.8:6969/announce"),
    ),
  );
  assert.ok(
    (await trackerMagnet(bigBuckBunnyMagnet, resolver)).includes(
      encodeURIComponent("udp://8.8.8.8:1337"),
    ),
  );

  const privateResolver = (async () => [
    { address: "127.0.0.1", family: 4 },
  ]) as unknown as typeof resolver;
  await assert.rejects(trackerMagnet(magnet, privateResolver), /política de segurança|privados/);
  await assert.rejects(
    trackerMagnet(`magnet:?xt=urn:btih:${hash}&tr=${encodeURIComponent("udp://127.0.0.1:80")}`),
    /política de segurança|privados/,
  );

  // HTTP, HTTPS, WS, WSS trackers are now supported when resolving to public IPs.
  const multiTrackerMagnet =
    `magnet:?xt=urn:btih:${hash}&dn=Multi&xl=1024&fc=3` +
    `&tr=${encodeURIComponent("udp://tracker1.example.org:6969/announce")}` +
    `&tr=${encodeURIComponent("http://tracker2.example.org/announce")}` +
    `&tr=${encodeURIComponent("https://tracker3.example.org/announce")}` +
    `&tr=${encodeURIComponent("ws://tracker4.example.org/announce")}` +
    `&tr=${encodeURIComponent("wss://tracker5.example.org/announce")}`;
  const multi = await resolveMagnetSources(multiTrackerMagnet, resolver);
  assert.equal(multi.trackers.length, 5);
  assert.ok(multi.trackers.includes("udp://8.8.8.8:6969/announce"));
  assert.ok(multi.trackers.includes("http://tracker2.example.org/announce"));
  assert.ok(multi.trackers.includes("https://tracker3.example.org/announce"));
  assert.ok(multi.trackers.includes("ws://tracker4.example.org/announce"));
  assert.ok(multi.trackers.includes("wss://tracker5.example.org/announce"));

  // Trackerless magnet (info hash only + optional dn/xl/fc) is accepted for DHT/PEX discovery.
  const trackerless = await resolveMagnetSources(`magnet:?xt=urn:btih:${hash}&dn=Sem+Tracker&fc=2`);
  assert.equal(trackerless.infoHash, hash);
  assert.deepEqual(trackerless.trackers, []);
  assert.deepEqual(trackerless.peers, []);
});

void test("fetchSafeMetadata blocks SSRF redirects, non-HTTPS, oversized bodies and pins DNS", async () => {
  const resolver = (async (hostname: string) => {
    if (hostname === "evil-internal.example.org")
      return [{ address: "169.254.169.254", family: 4 }];

    return [{ address: "93.184.216.34", family: 4 }];
  }) as unknown as typeof Lookup;

  const pinnedLookups: string[] = [];
  const makeRequester = (
    respond: (url: string) => {
      statusCode: number;
      headers?: Record<string, string>;
      body?: Buffer;
    },
  ) =>
    ((options: Record<string, unknown>, callback: (res: IncomingMessage) => void) => {
      const req = Object.assign(new EventEmitter(), {
        destroy: (error?: Error) => {
          if (error) queueMicrotask(() => req.emit("error", error));
        },
        end: () => {
          const lookupFn = options.lookup as (
            host: string,
            opts: { all?: boolean },
            cb: (err: null, records: Array<{ address: string; family: number }>) => void,
          ) => void;
          lookupFn(String(options.hostname), { all: true }, (_err, records) => {
            pinnedLookups.push(records[0]!.address);
          });

          const reply = respond(`https://${String(options.hostname)}${String(options.path)}`);
          const res = Object.assign(new EventEmitter(), {
            statusCode: reply.statusCode,
            headers: reply.headers ?? {},
            resume: () => {},
          }) as unknown as IncomingMessage;
          queueMicrotask(() => {
            callback(res);
            if (reply.body) {
              res.emit("data", reply.body);
              res.emit("end");
            }
          });
        },
      }) as unknown as ClientRequest;

      return req;
    }) as unknown as typeof HttpsRequest;

  const validBody = await fetchSafeMetadata("https://webtorrent.io/torrents/bbb.torrent", {
    resolver,
    requester: makeRequester((url) =>
      url.endsWith("bbb.torrent")
        ? { statusCode: 302, headers: { location: "https://cdn.webtorrent.io/bbb-final.torrent" } }
        : { statusCode: 200, body: Buffer.from("d4:infod1:ai1eee") },
    ),
  });
  assert.equal(validBody.toString("utf8"), "d4:infod1:ai1eee");
  assert.deepEqual(pinnedLookups, ["93.184.216.34", "93.184.216.34"]);

  await assert.rejects(
    fetchSafeMetadata("http://webtorrent.io/torrents/bbb.torrent", { resolver }),
    /bloqueada|inválida/,
  );
  await assert.rejects(
    fetchSafeMetadata("https://webtorrent.io/torrents/bbb.torrent", {
      resolver,
      requester: makeRequester(() => ({
        statusCode: 302,
        headers: { location: "https://127.0.0.1/secret.torrent" },
      })),
    }),
    /bloqueada|inválida/,
  );
  await assert.rejects(
    fetchSafeMetadata("https://webtorrent.io/torrents/bbb.torrent", {
      resolver,
      requester: makeRequester(() => ({
        statusCode: 302,
        headers: { location: "https://evil-internal.example.org/meta.torrent" },
      })),
    }),
    /SSRF/,
  );
  await assert.rejects(
    fetchSafeMetadata("https://webtorrent.io/torrents/bbb.torrent", {
      resolver,
      maxBytes: 8,
      requester: makeRequester(() => ({ statusCode: 200, body: Buffer.alloc(16, 1) })),
    }),
    /limite/,
  );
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
    assert.equal(repository.get(first.id)?.magnet, (await validateMagnet(magnet)).magnet);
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

void test("metadata limits allow multi-GB videos larger than RAM cache and report specific causes", async () => {
  const { guardMetadata, validateTorrentMetadata } =
    await import("../src/modules/video/torrent/metadata.js");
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

  // Total video size (3.78 GB) must NEVER be capped to the temporary RAM cache (256 MB).
  const multiGb = {
    ...base,
    length: 3_784_908_073,
    pieceLength: 16 * 1024 ** 2,
    files: [{ name: "movie.mkv", path: "movie.mkv", length: 3_784_908_073, offset: 0 }],
    pieces: Array(226).fill("0".repeat(40)),
  };
  assert.equal(validateTorrentMetadata(multiGb, hash, 256 * 1024 ** 2).length, 3_784_908_073);

  assert.throws(
    () => validateTorrentMetadata({ ...base, infoHash: "b".repeat(40) }, hash, 128 * 1024),
    /diverge/,
  );
  assert.throws(
    () => validateTorrentMetadata({ ...base, pieceLength: 1024 ** 3 }, hash, 128 * 1024),
    /Tamanho de piece/,
  );
  assert.throws(
    () => validateTorrentMetadata({ ...base, length: -1 }, hash, 128 * 1024),
    /Tamanho total inválido/,
  );
  assert.throws(
    () =>
      validateTorrentMetadata(
        { ...base, files: Array.from({ length: 1001 }, () => base.files[0]!) },
        hash,
        128 * 1024,
      ),
    /limite de 1000 arquivos/,
  );
  assert.throws(
    () =>
      validateTorrentMetadata(
        { ...base, files: [{ ...base.files[0]!, length: Number.MAX_SAFE_INTEGER + 1 }] },
        hash,
        128 * 1024,
      ),
    /tamanho ou offset inválido/,
  );
  assert.throws(
    () =>
      validateTorrentMetadata(
        { ...base, files: [{ ...base.files[0]!, path: "../video.mp4" }] },
        hash,
        128 * 1024,
      ),
    /Caminho de arquivo inseguro/,
  );

  // Verify guardMetadata uses public `metadata` event, logs original error, and surfaces real cause.
  const warnings: Array<{ bindings: Record<string, unknown>; message: string }> = [];
  let destroyed = false;
  let capturedError: Error | undefined;
  const fakeTorrent = Object.assign(new EventEmitter(), {
    destroyed: false,
    infoHash: hash,
    metadata: Buffer.alloc(64),
    length: 1024,
    pieceLength: 16384,
    pieces: ["0".repeat(40)],
    files: [{ name: "evil.mp4", path: "../evil.mp4", length: 1024, offset: 0 }],
    destroy: (_opts: unknown, cb?: () => void) => {
      destroyed = true;
      cb?.();
    },
  });
  guardMetadata(
    fakeTorrent as never,
    hash,
    128 * 1024,
    (error) => {
      capturedError = error;
    },
    {
      warn: (bindings, message) => warnings.push({ bindings, message }),
      error: () => {},
    },
  );
  fakeTorrent.emit("metadata");
  assert.equal(destroyed, true);
  assert.match(capturedError?.message ?? "", /Caminho de arquivo inseguro/);
  assert.equal(warnings.length, 1);
  assert.equal(warnings[0]?.bindings.infoHash, hash);
});

void test("exact test magnet link with xl and malformed trackers parses cleanly and diagnoses trackers", async () => {
  const parsed = await validateMagnet(malformedTrackersMagnet);
  assert.equal(parsed.infoHash, "d9d861b34ba077a28451c0bd7359b68ca19cec53");
  assert.equal(parsed.name, "Homem-AranhaUmNovoDia.2026.1080p.WEB-DL.x264.DUAL.5.1");
  assert.equal(parsed.exactLength, 3_784_908_073);
  assert.deepEqual(parsed.trackers, []);
  assert.deepEqual(parsed.discarded, [
    { param: "tr", reason: "invalid" },
    { param: "tr", reason: "invalid" },
    { param: "tr", reason: "invalid" },
  ]);
  assert.equal(parsed.magnet.includes("udptracker."), false);
  assert.equal(parsed.magnet.includes("xl=3784908073"), true);

  // Malformed trackers are discarded individually; magnet still proceeds to DHT/PEX discovery.
  const fallback = await resolveMagnetSources(malformedTrackersMagnet);
  assert.equal(fallback.infoHash, "d9d861b34ba077a28451c0bd7359b68ca19cec53");
  assert.deepEqual(fallback.trackers, []);
  assert.equal(fallback.discarded.length, 3);

  // When a valid UDP tracker is also present, malformed trackers are discarded individually and resolution succeeds.
  const resolver = (async () => [
    { address: "93.184.216.34", family: 4 },
  ]) as unknown as typeof Lookup;
  const withValidTracker = `${malformedTrackersMagnet}&tr=${encodeURIComponent("udp://tracker.opentrackr.org:1337/announce")}`;
  const resolved = await resolveMagnetSources(withValidTracker, resolver);
  assert.equal(resolved.infoHash, "d9d861b34ba077a28451c0bd7359b68ca19cec53");
  assert.deepEqual(resolved.trackers, ["udp://93.184.216.34:1337/announce"]);
  assert.equal(
    resolved.discarded.filter((item) => item.param === "tr" && item.reason === "invalid").length,
    3,
  );
});
