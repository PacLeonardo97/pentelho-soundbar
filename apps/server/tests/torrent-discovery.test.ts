import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import type { lookup as Lookup } from "node:dns/promises";
import { mkdtempSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import Database from "better-sqlite3";
import { Client as DHT } from "bittorrent-dht";
import WebTorrent, { type Torrent } from "webtorrent";

import { TORRENT_LIMITS } from "../src/config/constants/torrent.constants.js";
import { runMediaTool } from "../src/modules/video/providers/local-video-provider.js";
import { DhtNodeRepository } from "../src/modules/video/torrent/dht-node-repository.js";
import { TorrentEngine } from "../src/modules/video/torrent/engine.js";
import {
  type ClientFactory,
  createPublicOnlyLookup,
  createPublicUdpSocket,
  createSafeTrackerAgents,
  destroyClient,
  resolveDhtBootstrapNodes,
  SharedTorrentRuntime,
} from "../src/modules/video/torrent/sdk.js";
import { resolveMagnetSources, validateMagnet } from "../src/modules/video/torrent/security.js";

const isolatedTorrentLimits = {
  ...TORRENT_LIMITS,
  root: mkdtempSync(join(tmpdir(), "soundbot-discovery-reg-")),
};

// eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration URL in test.
const dhtMigrationSql = readFileSync(
  new URL("../migrations/009_dht_nodes.sql", import.meta.url),
  "utf8",
);

void test("magnet validation accepts Base32, hex, optional dn/xl/fc and trackerless magnets", async () => {
  const base32 = "magnet:?xt=urn:btih:3WBFL3G4PSRV7MF3QEJSHW6QMW5B63I4&dn=Demo&xl=500000&fc=4";
  const parsed = await validateMagnet(base32);
  assert.equal(parsed.infoHash, "dd8255ecdc7ca35fb0bb811323dbd065ba1f6d1c");
  assert.equal(parsed.name, "Demo");
  assert.equal(parsed.exactLength, 500000);
  assert.equal(parsed.fileCount, 4);
  assert.ok(parsed.magnet.includes("fc=4"));

  const resolved = await resolveMagnetSources(base32);
  assert.equal(resolved.infoHash, "dd8255ecdc7ca35fb0bb811323dbd065ba1f6d1c");
  assert.deepEqual(resolved.trackers, []);
});

void test("dynamic SSRF guards block private IPs on DHT UDP sockets, DNS lookup, and HTTP tracker redirects", async () => {
  // 1. Public-only UDP socket blocks loopback and RFC1918 destinations for DHT.
  const udp = createPublicUdpSocket();
  try {
    await new Promise<void>((resolve, reject) => {
      udp.bind(0, "127.0.0.1", () => resolve());
      udp.once("error", reject);
    });

    for (const privateIp of ["127.0.0.1", "10.0.0.1", "192.168.1.1", "169.254.169.254", "::1"]) {
      await assert.rejects(
        new Promise<void>((resolve, reject) =>
          udp.send(Buffer.from("ping"), 6881, privateIp, (err) => (err ? reject(err) : resolve())),
        ),
        /política de segurança/,
      );
    }
  } finally {
    udp.close();
  }

  // 1b. resolveDhtBootstrapNodes keeps only public IPv4 addresses and filters out private IPs.
  const resolvedBootstrap = await resolveDhtBootstrapNodes(
    (async (host: string) => {
      if (host === "dht.transmissionbt.com")
        return [
          { address: "212.129.33.59", family: 4 },
          { address: "127.0.0.1", family: 4 },
        ];

      return [{ address: "10.0.0.1", family: 4 }];
    }) as unknown as typeof Lookup,
    [
      ["dht.transmissionbt.com", 6881],
      ["private.example.org", 6881],
    ],
  );
  assert.deepEqual(resolvedBootstrap, ["212.129.33.59:6881"]);

  // 2. Public-only DNS lookup blocks localhost and private records.
  const lookup = createPublicOnlyLookup((async (host: string) => {
    if (host === "rebind.example.org") return [{ address: "127.0.0.1", family: 4 }];

    return [{ address: "93.184.216.34", family: 4 }];
  }) as unknown as typeof Lookup);

  await assert.rejects(
    new Promise<string>((resolve, reject) =>
      lookup("rebind.example.org", {}, (err, address) => (err ? reject(err) : resolve(address))),
    ),
    /política de segurança/,
  );

  // 3. Safe HTTP tracker agent blocks direct requests and redirects to loopback/private hosts.
  const localServer = createServer((_req, res) => {
    res.writeHead(200);
    res.end("secret-internal-data");
  });
  await new Promise<void>((resolve) => localServer.listen(0, "127.0.0.1", resolve));

  const localPort = (localServer.address() as { port: number }).port;
  try {
    const proxyOpts = createSafeTrackerAgents();
    assert.equal(proxyOpts.socksProxy, null);
    assert.equal(JSON.parse(JSON.stringify(proxyOpts.socksProxy)), null);
    await assert.rejects(
      fetch(`http://127.0.0.1:${localPort}/announce`, {
        dispatcher: proxyOpts.httpAgent,
      } as RequestInit),
    );
  } finally {
    localServer.closeAllConnections();
    await new Promise<void>((resolve) => localServer.close(() => resolve()));
  }
});

void test("TorrentEngine differentiates DHT unavailable, tracker unavailable, no peers, and metadata timeout", async () => {
  const hash = "b".repeat(40);
  const trackerless = `magnet:?xt=urn:btih:${hash}`;

  // 1. DHT unavailable with no trackers
  const dhtFailEngine = new TorrentEngine(
    async (magnet) => ({
      client: new WebTorrent({
        dht: false,
        tracker: false,
        lsd: false,
        utPex: false,
        natUpnp: false,
        natPmp: false,
        utp: false,
        webSeeds: false,
      }),
      magnet,
      trackers: [],
      peers: [],
      dhtError: () => new Error("UDP bind failed"),
    }),
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(dhtFailEngine.metadata(trackerless), /DHT indisponível/);

  // 2. No peers found (timeout with 0 peers, no tracker failures)
  const noPeersEngine = new TorrentEngine(
    async (magnet) => ({
      client: new WebTorrent({
        dht: false,
        tracker: false,
        lsd: false,
        utPex: false,
        natUpnp: false,
        natPmp: false,
        utp: false,
        webSeeds: false,
      }),
      magnet,
      trackers: [],
      peers: [],
    }),
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(noPeersEngine.metadata(trackerless), /Nenhum peer encontrado/);

  // 3. Tracker unavailable (warning emitted + 0 peers)
  const trackerFailEngine = new TorrentEngine(
    async (magnet) => {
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
      client.on("add", (t) => {
        queueMicrotask(() => t.emit("warning", new Error("tracker unreachable")));
      });

      return {
        client,
        magnet,
        trackers: ["udp://8.8.8.8:6969/announce"],
        peers: [],
      };
    },
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(trackerFailEngine.metadata(trackerless), /Tracker indisponível/);
});

void test(
  "E2E DHT discovery: trackerless magnet, invalid tracker fallback, shared client reuse, HTTP Range seek, and clean torrent removal",
  { timeout: 30000 },
  async () => {
    const dir = mkdtempSync(join(tmpdir(), "soundbot-dht-e2e-"));
    const input = join(dir, "dht-authorized.mp4");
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
      "2",
      "-c:v",
      "mpeg4",
      "-c:a",
      "aac",
      "-movflags",
      "+faststart",
      input,
    ]);

    // Local isolated DHT bootstrap router (authorized test swarm on loopback)
    const router = new DHT({ bootstrap: false });
    await new Promise<void>((resolve) => router.listen(0, "127.0.0.1", resolve));

    const routerPort = (router.address() as { port: number }).port;
    const bootstrap = [`127.0.0.1:${routerPort}`];

    const seed = new WebTorrent({
      dht: { bootstrap },
      tracker: false,
      lsd: false,
      utPex: true,
      natUpnp: false,
      natPmp: false,
      utp: false,
      webSeeds: false,
    });
    seed.on("error", () => {});

    const sharedClient = new WebTorrent({
      dht: { bootstrap },
      tracker: false,
      lsd: false,
      utPex: true,
      natUpnp: false,
      natPmp: false,
      utp: false,
      webSeeds: false,
    });
    sharedClient.on("error", () => {});

    let session: Awaited<ReturnType<TorrentEngine["open"]>> | undefined;
    try {
      const seeded = await new Promise<Torrent>((resolve, reject) => {
        seed.once("error", reject);
        seed.seed(input, { name: "dht-authorized.mp4", announce: [], pieceLength: 16384 }, resolve);
      });
      // Announce explicitly to the local DHT router so lookup finds the seeder immediately.
      const seedDht = Reflect.get(seed, "dht") as {
        announce: (hash: string, port: number, cb: () => void) => void;
      };
      await new Promise<void>((resolve) =>
        seedDht.announce(seeded.infoHash, seed.torrentPort, () => resolve()),
      );

      // Trackerless magnet (only info hash + dn + fc — NO tr, NO x.pe!)
      const trackerlessMagnet = `magnet:?xt=urn:btih:${seeded.infoHash}&dn=DHT+Video&fc=1`;
      // Magnet with an invalid/unreachable tracker + working DHT
      const magnetWithBadTracker = `magnet:?xt=urn:btih:${seeded.infoHash}&dn=DHT+Video&tr=${encodeURIComponent("udp://invalid.tracker.test:6969/announce")}`;

      const factory: ClientFactory = async (magnet) => ({
        client: sharedClient,
        shared: true,
        magnet,
      });

      const infoLogs: Array<{ bindings: Record<string, unknown>; message: string }> = [];
      const engine = new TorrentEngine(
        factory,
        {
          ...isolatedTorrentLimits,
          cacheBytes: 256 * 1024,
          windowBytes: 128 * 1024,
          metadataTimeoutMs: 15000,
          stalledTimeoutMs: 8000,
        },
        {
          info: (bindings, message) => infoLogs.push({ bindings, message }),
          warn: () => {},
          error: () => {},
        },
      );

      // 1. Trackerless magnet resolves via DHT and removes torrent from shared client
      const metadata = await engine.metadata(trackerlessMagnet);
      assert.equal(metadata.infoHash, seeded.infoHash);
      assert.equal(metadata.files.length, 1);
      assert.equal(sharedClient.torrents.length, 0, "Torrent must be removed after metadata()");
      assert.equal(sharedClient.destroyed, false, "Shared client must stay alive");
      assert.ok(
        infoLogs.some(
          (entry) =>
            entry.message === "torrent peers and metadata resolved" &&
            typeof entry.bindings.metadataRetrievalMs === "number" &&
            typeof entry.bindings.peerDiscoveryMs === "number",
        ),
        "Engine must log discovery mechanism, peer discovery time, and metadata retrieval time",
      );

      // 2. Consecutive magnet with invalid tracker falls back to working DHT reusing same client
      const meta2 = await engine.metadata(magnetWithBadTracker);
      assert.equal(meta2.infoHash, seeded.infoHash);
      assert.equal(sharedClient.torrents.length, 0);

      // 3. Open session, probe with ffprobe, test HTTP Range start & mid-file seek, and verify clean close
      const file = metadata.files[0]!;
      session = await engine.open(trackerlessMagnet, file.index, {
        path: file.path,
        sizeBytes: file.sizeBytes,
      });

      const r1 = await fetch(session.url, { headers: { Range: "bytes=0-4095" } });
      assert.equal(r1.status, 206);
      assert.equal((await r1.arrayBuffer()).byteLength, 4096);

      const mid = Math.floor(file.sizeBytes / 2);
      const r2 = await fetch(session.url, { headers: { Range: `bytes=${mid}-${mid + 4095}` } });
      assert.equal(r2.status, 206);
      assert.equal((await r2.arrayBuffer()).byteLength, 4096);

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
      assert.ok(Number(probe.format.duration) > 1.5);
      assert.ok(probe.streams.some((s) => s.codec_type === "video"));

      await session.close();
      session = undefined;
      assert.equal(
        sharedClient.torrents.length,
        0,
        "Torrent must be removed after session.close()",
      );
      assert.equal(
        sharedClient.destroyed,
        false,
        "Shared client must stay alive after session.close()",
      );
    } finally {
      await session?.close();
      await destroyClient(sharedClient);
      await destroyClient(seed);
      await new Promise<void>((resolve) => router.destroy(() => resolve()));
    }
  },
);

void test(
  "Private torrents (BEP 27) disable DHT and PEX discovery",
  { timeout: 15000 },
  async () => {
    const router = new DHT({ bootstrap: false });
    await new Promise<void>((resolve) => router.listen(0, "127.0.0.1", resolve));

    const routerPort = (router.address() as { port: number }).port;
    const client = new WebTorrent({
      dht: { bootstrap: [`127.0.0.1:${routerPort}`] },
      tracker: false,
      lsd: false,
      utPex: true,
      natUpnp: false,
      natPmp: false,
      utp: false,
      webSeeds: false,
    });
    try {
      const hash = "c".repeat(40);
      const added = client.add(`magnet:?xt=urn:btih:${hash}`, {
        private: true,
        deselect: true,
      });
      await new Promise((resolve) => setTimeout(resolve, 100));
      assert.equal(added.private, true);

      const discovery = Reflect.get(added, "discovery") as { dht?: unknown } | undefined;
      assert.equal(Boolean(discovery?.dht), false, "Private torrent must not use DHT discovery");
    } finally {
      await destroyClient(client);
      await new Promise<void>((resolve) => router.destroy(() => resolve()));
    }
  },
);

void test("SQLite DhtNodeRepository persists only public IPv4 nodes, prunes stale/failing/private rows, and enforces capacity", () => {
  const db = new Database(":memory:");
  try {
    db.exec(dhtMigrationSql);

    const repo = new DhtNodeRepository(db);
    const upserted = repo.upsertMany(
      [
        { host: "212.129.33.59", port: 6881 },
        { host: "87.98.162.88", port: 6881 },
        { host: "127.0.0.1", port: 6881 },
        { host: "10.0.0.5", port: 6881 },
        { host: "192.168.1.10", port: 6881 },
        { host: "169.254.169.254", port: 6881 },
        { host: "::1", port: 6881 },
        { host: "212.129.33.59", port: 6881 }, // duplicate
      ],
      "dht",
    );
    assert.equal(upserted.saved, 2);
    assert.equal(upserted.discarded, 5);
    assert.equal(repo.count(), 2);

    // Inject tampered private row + stale row directly in SQLite and verify load & prune clean them up.
    db.prepare("INSERT INTO dht_nodes(host, port, source) VALUES ('127.0.0.1', 6881, 'dht')").run();
    db.prepare(
      "INSERT INTO dht_nodes(host, port, source, last_seen_at) VALUES ('93.184.216.34', 6881, 'dht', datetime('now', '-10 days'))",
    ).run();

    const loaded = repo.loadCandidates(10);
    assert.deepEqual(loaded.nodes, [
      { host: "212.129.33.59", port: 6881 },
      { host: "87.98.162.88", port: 6881 },
    ]);
    assert.equal(loaded.discarded, 1, "Tampered private IPv4 row must be discarded and deleted");

    // Repeated failures remove unavailable node
    assert.equal(repo.recordFailure({ host: "87.98.162.88", port: 6881 }), false);
    assert.equal(repo.recordFailure({ host: "87.98.162.88", port: 6881 }), false);
    assert.equal(repo.recordFailure({ host: "87.98.162.88", port: 6881 }), true);

    const pruned = repo.prune({ maxAgeDays: 7, maxNodes: 10 });
    assert.equal(pruned, 1, "Stale node older than 7 days must be pruned");
    assert.equal(repo.count(), 1);
  } finally {
    db.close();
  }
});

void test("Tixati strategy: SharedTorrentRuntime boots from persisted SQLite nodes without querying public bootstrap servers and ingests BEP 5 PORT nodes", async () => {
  const db = new Database(":memory:");
  let bootstrapDnsCalls = 0;
  const trackingResolver = (async () => {
    bootstrapDnsCalls++;

    return [{ address: "212.129.33.59", family: 4 }];
  }) as unknown as typeof Lookup;

  const repo = new DhtNodeRepository(db);
  let runtime: SharedTorrentRuntime | undefined;
  try {
    db.exec(dhtMigrationSql);

    // Seed 16 verified public IPv4 nodes in SQLite (simulating a previously warmed SoundBot instance).
    const persisted = Array.from({ length: 16 }, (_, i) => ({
      host: `93.184.216.${10 + i}`,
      port: 6881,
    }));

    repo.upsertMany(persisted, "dht");

    runtime = new SharedTorrentRuntime(undefined, {
      nodeStore: repo,
      resolver: trackingResolver,
    });
    await runtime.initialize();

    const stats = runtime.stats();
    assert.equal(stats.bootstrapMode, "persisted");
    assert.equal(stats.restoredNodes, 16);
    assert.equal(stats.knownNodes, 16);
    assert.equal(
      bootstrapDnsCalls,
      0,
      "Public bootstrap servers must not be queried at startup when SQLite already has enough nodes",
    );

    // BEP 5 PORT ingestion accepts public IPv4 and discards private IPs
    runtime.recordPeerPortNode("87.98.162.88", 51413);
    runtime.recordPeerPortNode("192.168.1.50", 51413);

    const updated = runtime.stats();
    assert.equal(updated.peerPortNodes, 1);
    assert.equal(updated.discardedNodes, 1);
    assert.equal(updated.knownNodes, 17);
  } finally {
    await runtime?.destroy();
    db.close();
  }
});

void test("TorrentEngine differentiates zero-node DHT bootstrap, healthy DHT no peers, peers without connection, connected no metadata, and cancellation", async () => {
  const hash = "d".repeat(40);
  const trackerless = `magnet:?xt=urn:btih:${hash}`;
  const makeIdleClient = () =>
    new WebTorrent({
      dht: false,
      tracker: false,
      lsd: false,
      utPex: false,
      natUpnp: false,
      natPmp: false,
      utp: false,
      webSeeds: false,
    });

  // 1. Bootstrap DHT with 0 nodes
  const zeroNodesEngine = new TorrentEngine(
    async (magnet) => ({
      client: makeIdleClient(),
      magnet,
      trackers: [],
      peers: [],
      dhtStats: () => ({
        bootstrapMode: "bootstrap",
        bootstrapState: "unavailable",
        listeningPort: 6881,
        bootstrapResolved: [],
        knownNodes: 0,
        restoredNodes: 0,
        discoveredNodes: 0,
        peerPortNodes: 0,
        discardedNodes: 0,
        availableNodes: 0,
        routingTableSize: 0,
        contingencyBootstrapActivations: 0,
        bootstrapStartedAtMs: 0,
        firstNodeMs: null,
        bootstrapReadyMs: 2500,
        bootstrapRecoveryAttempts: 5,
        peersDiscovered: 0,
        queriesSent: 10,
        responsesReceived: 0,
        blockedSends: 0,
        lastError: null,
      }),
    }),
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(zeroNodesEngine.metadata(trackerless), /zero nós/);

  // 2. Healthy DHT, but no peers for info hash
  const healthyNoPeersEngine = new TorrentEngine(
    async (magnet) => ({
      client: makeIdleClient(),
      magnet,
      trackers: [],
      peers: [],
      dhtStats: () => ({
        bootstrapMode: "persisted",
        bootstrapState: "ready",
        listeningPort: 6881,
        bootstrapResolved: [],
        knownNodes: 40,
        restoredNodes: 32,
        discoveredNodes: 32,
        peerPortNodes: 2,
        discardedNodes: 0,
        availableNodes: 32,
        routingTableSize: 32,
        contingencyBootstrapActivations: 0,
        bootstrapStartedAtMs: 0,
        firstNodeMs: 150,
        bootstrapReadyMs: 1200,
        bootstrapRecoveryAttempts: 0,
        peersDiscovered: 0,
        queriesSent: 40,
        responsesReceived: 35,
        blockedSends: 0,
        lastError: null,
      }),
    }),
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(
    healthyNoPeersEngine.metadata(trackerless),
    /DHT funcional, porém nenhum peer encontrado/,
  );

  // 3. Peers discovered, but no connection established
  const peersNoConnEngine = new TorrentEngine(
    async (magnet) => {
      const client = makeIdleClient();
      client.on("add", (t) => {
        queueMicrotask(() => t.emit("peer", "93.184.216.34:6881"));
      });

      return { client, magnet, trackers: [], peers: [] };
    },
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(
    peersNoConnEngine.metadata(trackerless),
    /Peers descobertos, porém nenhuma conexão foi estabelecida/,
  );

  // 4. Connection established, but no metadata received
  const connectedNoMetaEngine = new TorrentEngine(
    async (magnet) => {
      const client = makeIdleClient();
      client.on("add", (t) => {
        queueMicrotask(() => t.emit("wire", {}));
      });

      return { client, magnet, trackers: [], peers: [] };
    },
    { ...isolatedTorrentLimits, metadataTimeoutMs: 120 },
  );
  await assert.rejects(
    connectedNoMetaEngine.metadata(trackerless),
    /Conexão estabelecida com peers, porém tempo limite excedido ao receber metadados/,
  );

  // 5. Cancellation during metadata resolution
  const cancelController = new AbortController();
  const cancelEngine = new TorrentEngine(
    async (magnet) => ({
      client: makeIdleClient(),
      magnet,
      trackers: [],
      peers: [],
    }),
    { ...isolatedTorrentLimits, metadataTimeoutMs: 5_000 },
  );
  setTimeout(() => cancelController.abort(), 50);
  await assert.rejects(
    cancelEngine.metadata(trackerless, cancelController.signal),
    /Resolução de metadados cancelada/,
  );
});
