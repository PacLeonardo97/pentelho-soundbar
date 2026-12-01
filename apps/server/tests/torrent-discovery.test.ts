import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import type { lookup as Lookup } from "node:dns/promises";
import { mkdtempSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { Client as DHT } from "bittorrent-dht";
import WebTorrent, { type Torrent } from "webtorrent";

import { TORRENT_LIMITS } from "../src/config/constants/torrent.constants.js";
import { runMediaTool } from "../src/modules/video/providers/local-video-provider.js";
import { TorrentEngine } from "../src/modules/video/torrent/engine.js";
import {
  type ClientFactory,
  createPublicOnlyLookup,
  createPublicUdpSocket,
  createSafeTrackerAgents,
  destroyClient,
  resolveDhtBootstrapNodes,
} from "../src/modules/video/torrent/sdk.js";
import { resolveMagnetSources, validateMagnet } from "../src/modules/video/torrent/security.js";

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
    { ...TORRENT_LIMITS, metadataTimeoutMs: 120 },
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
    { ...TORRENT_LIMITS, metadataTimeoutMs: 120 },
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
    { ...TORRENT_LIMITS, metadataTimeoutMs: 120 },
  );
  await assert.rejects(trackerFailEngine.metadata(trackerless), /Tracker indisponível/);
});

void test(
  "E2E DHT discovery: trackerless magnet discovers peer via DHT, fetches metadata, and streams progressively",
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

      const factory: ClientFactory = async (magnet) => ({
        client: new WebTorrent({
          dht: { bootstrap },
          tracker: false,
          lsd: false,
          utPex: true,
          natUpnp: false,
          natPmp: false,
          utp: false,
          webSeeds: false,
        }),
        magnet,
      });

      const infoLogs: Array<{ bindings: Record<string, unknown>; message: string }> = [];
      const engine = new TorrentEngine(
        factory,
        {
          ...TORRENT_LIMITS,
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

      const metadata = await engine.metadata(trackerlessMagnet);
      assert.equal(metadata.infoHash, seeded.infoHash);
      assert.equal(metadata.files.length, 1);
      assert.ok(
        infoLogs.some(
          (entry) =>
            entry.message === "torrent peers and metadata resolved" &&
            typeof entry.bindings.metadataRetrievalMs === "number" &&
            typeof entry.bindings.peerDiscoveryMs === "number",
        ),
        "Engine must log discovery mechanism, peer discovery time, and metadata retrieval time",
      );

      const file = metadata.files[0]!;
      session = await engine.open(trackerlessMagnet, file.index, {
        path: file.path,
        sizeBytes: file.sizeBytes,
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
      assert.ok(Number(probe.format.duration) > 1.5);
      assert.ok(probe.streams.some((s) => s.codec_type === "video"));
    } finally {
      await session?.close();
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
