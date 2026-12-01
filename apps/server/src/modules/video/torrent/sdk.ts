import { randomBytes } from "node:crypto";
import { createSocket, type Socket } from "node:dgram";
import { lookup as dnsLookup } from "node:dns/promises";
import { Agent as HttpAgent, request as httpRequest } from "node:http";
import { Agent as HttpsAgent, request as httpsRequest } from "node:https";
import type { LookupFunction } from "node:net";
import { isIP } from "node:net";
import { performance } from "node:perf_hooks";

import type WebTorrent from "webtorrent";
import type { Torrent as SdkTorrent } from "webtorrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { noopTorrentLogger, type TorrentLogger } from "./metadata.js";
import {
  type DnsResolver,
  publicAddress,
  resolveMagnetSources,
  resolvePublicHost,
  torrentError,
  type VerifiedMetadataSource,
} from "./security.js";

const DEFAULT_DHT_BOOTSTRAP_HOSTS: ReadonlyArray<readonly [string, number]> = [
  ["dht.transmissionbt.com", 6881],
  ["dht.libtorrent.org", 25401],
  ["router.bittorrent.com", 6881],
  ["router.utorrent.com", 6881],
  ["dht.aelitis.com", 6881],
];

const DHT_MIN_HEALTHY_NODES = 16;

export type DhtDiagnostics = {
  listeningPort: number | null;
  bootstrapResolved: string[];
  bootstrapStartedAtMs: number;
  bootstrapReadyMs: number | null;
  nodesDiscovered: number;
  routingTableSize: number;
  peersDiscovered: number;
  queriesSent: number;
  responsesReceived: number;
  blockedSends: number;
  lastError: string | null;
};

export type Torrent = SdkTorrent & {
  destroyed: boolean;
  peerAddresses?: string[];
  bitfield: { get(index: number): boolean };
  store: {
    get(
      index: number,
      options: { offset?: number; length?: number },
      callback: (error: Error | null, data?: Buffer) => void,
    ): void;
  };
};
export type Client = WebTorrent;
export type ClientFactory = (
  magnet: string,
  signal?: AbortSignal,
) => Promise<{
  client: Client;
  magnet: string;
  shared?: boolean;
  metadataSources?: VerifiedMetadataSource[];
  trackers?: string[];
  peers?: string[];
  dhtError?: () => Error | undefined;
  dhtStats?: () => DhtDiagnostics | undefined;
  ensureDhtReady?: () => Promise<void>;
}>;

type DispatchOptions = {
  origin?: string | URL;
  path: string;
  method?: string;
  headers?: Record<string, string | string[]> | string[];
};

type DispatchHandler = {
  onConnect?: (abort: (err?: Error) => void) => void;
  onHeaders?: (
    statusCode: number,
    headers: Buffer[] | null,
    resume: () => void,
    statusText: string,
  ) => boolean | void;
  onData?: (chunk: Buffer) => boolean | void;
  onComplete?: (trailers: Buffer[] | null) => void;
  onError?: (err: Error) => void;
};

const MAX_TRACKER_REDIRECTS = 3;

/** DNS lookup guard rejecting private, loopback, link-local, CGNAT, and internal hosts on every connection. */
export function createPublicOnlyLookup(resolver?: DnsResolver): LookupFunction {
  return (hostname, options, callback) => {
    const family = typeof options === "object" && options.family === 4 ? 4 : undefined;
    const all = typeof options === "object" && Boolean(options.all);
    void resolvePublicHost(hostname, resolver, family).then(
      (result) => {
        if (!result.ok) {
          const error = Object.assign(
            torrentError("Conexão bloqueada por política de segurança", 400),
            { code: "EACCES" },
          );
          if (all) callback(error, []);
          else callback(error, "", 4);

          return;
        }

        if (all) callback(null, [{ address: result.address, family: result.family }]);
        else callback(null, result.address, result.family);
      },
      (error: unknown) => {
        const failure = error instanceof Error ? error : new Error(String(error));
        if (all) callback(failure, []);
        else callback(failure, "", 4);
      },
    );
  };
}

function normalizeDispatchHeaders(
  raw?: Record<string, string | string[]> | string[],
): Record<string, string | string[]> {
  if (!raw) return {};
  if (!Array.isArray(raw)) return raw;

  const headers: Record<string, string | string[]> = {};

  for (let i = 0; i + 1 < raw.length; i += 2) {
    const key = raw[i]!;
    const value = raw[i + 1]!;
    headers[key] = value;
  }

  return headers;
}

function dispatchWithAgent(
  agent: HttpAgent | HttpsAgent,
  opts: DispatchOptions,
  handler: DispatchHandler,
  hop = 0,
): boolean {
  const target = new URL(opts.path, opts.origin);
  if (target.protocol !== "http:" && target.protocol !== "https:") {
    handler.onError?.(torrentError("Conexão bloqueada por política de segurança", 400));

    return true;
  }

  const bareHost = target.hostname.replace(/^\[|\]$/g, "");
  if (isIP(bareHost) && !publicAddress(bareHost)) {
    handler.onError?.(torrentError("Conexão bloqueada por política de segurança", 400));

    return true;
  }

  const requester = target.protocol === "https:" ? httpsRequest : httpRequest;
  const req = requester(
    {
      protocol: target.protocol,
      hostname: bareHost,
      port: target.port ? Number(target.port) : undefined,
      path: `${target.pathname}${target.search}`,
      method: opts.method ?? "GET",
      headers: normalizeDispatchHeaders(opts.headers),
      agent,
    },
    (res) => {
      const status = res.statusCode ?? 200;
      if ([301, 302, 303, 307, 308].includes(status) && res.headers.location) {
        res.resume();
        if (hop >= MAX_TRACKER_REDIRECTS) {
          handler.onError?.(torrentError("Limite de redirecionamentos excedido no tracker", 502));

          return;
        }

        try {
          const next = new URL(res.headers.location, target);
          dispatchWithAgent(
            agent,
            { ...opts, origin: next.origin, path: `${next.pathname}${next.search}` },
            handler,
            hop + 1,
          );
        } catch {
          handler.onError?.(torrentError("Redirecionamento inválido no tracker", 502));
        }

        return;
      }

      const rawHeaders: Buffer[] = [];

      for (const header of res.rawHeaders) rawHeaders.push(Buffer.from(header));

      handler.onHeaders?.(status, rawHeaders, () => res.resume(), res.statusMessage ?? "");
      res.on("data", (chunk: Buffer) => {
        handler.onData?.(chunk);
      });
      res.on("end", () => {
        handler.onComplete?.([]);
      });
      res.on("error", (err) => {
        handler.onError?.(err);
      });
    },
  );
  req.on("error", (err) => handler.onError?.(err));
  handler.onConnect?.(() => req.destroy());
  req.end();

  return true;
}

/**
 * Dual-purpose HTTP/HTTPS tracker agent:
 * - Works as a standard Node `http.Agent`/`https.Agent` for `ws:`/`wss:` trackers.
 * - Implements `dispatch()` for Node's built-in `fetch` used by `bittorrent-tracker` HTTP/HTTPS trackers.
 * Every connection and redirect hop enforces public-only DNS resolution.
 */
export function createSafeTrackerAgents(resolver?: DnsResolver) {
  const lookup = createPublicOnlyLookup(resolver);

  const assertSafeHost = (options: { host?: string | null; hostname?: string | null }) => {
    const raw = (options.host ?? options.hostname ?? "").replace(/^\[|\]$/g, "");
    if (raw && isIP(raw) && !publicAddress(raw)) {
      throw Object.assign(torrentError("Conexão bloqueada por política de segurança", 400), {
        code: "EACCES",
      });
    }
  };

  class SafeHttpAgent extends HttpAgent {
    override createConnection(
      options: Parameters<HttpAgent["createConnection"]>[0],
      callback?: Parameters<HttpAgent["createConnection"]>[1],
    ) {
      assertSafeHost(options);

      return super.createConnection(options, callback);
    }
    dispatch(opts: DispatchOptions, handler: DispatchHandler) {
      return dispatchWithAgent(this, opts, handler);
    }
  }

  class SafeHttpsAgent extends HttpsAgent {
    override createConnection(
      options: Parameters<HttpsAgent["createConnection"]>[0],
      callback?: Parameters<HttpsAgent["createConnection"]>[1],
    ) {
      assertSafeHost(options);

      return super.createConnection(options, callback);
    }
    dispatch(opts: DispatchOptions, handler: DispatchHandler) {
      return dispatchWithAgent(this, opts, handler);
    }
  }

  return {
    httpAgent: new SafeHttpAgent({ lookup, keepAlive: false }),
    httpsAgent: new SafeHttpsAgent({ lookup, keepAlive: false }),
    // bittorrent-tracker's UDPTracker calls JSON.parse(JSON.stringify(proxyOpts.socksProxy));
    // null serializes cleanly to "null" whereas undefined crashes JSON.parse("undefined").
    socksProxy: null,
  };
}

/**
 * Public-only UDP socket for `bittorrent-dht` (`k-rpc-socket`).
 * Blocks any outbound DHT query to private, loopback, link-local, or CGNAT addresses.
 */
/**
 * Public-only IPv4 UDP socket for `bittorrent-dht` (`k-rpc-socket`).
 * Validates every outbound UDP destination (IPv4 literal or hostname) against `publicAddress()`
 * without interfering with local `bind("0.0.0.0")` or crashing the shared DHT client when
 * a remote DHT node advertises a private/LAN IP.
 */
export function createPublicUdpSocket(
  resolver?: DnsResolver,
  counters?: { queriesSent: number; responsesReceived: number; blockedSends: number },
): Socket {
  const socket = createSocket("udp4");
  const rawSend = socket.send.bind(socket);

  if (counters) {
    socket.on("message", () => {
      counters.responsesReceived++;
    });
  }

  socket.send = ((...args: unknown[]) => {
    const callback =
      typeof args[args.length - 1] === "function"
        ? (args[args.length - 1] as (err: Error | null, bytes?: number) => void)
        : undefined;
    // Standard dgram.Socket.send signatures:
    // (msg, port, address[, cb]) OR (msg, offset, length, port, address[, cb])
    const hasOffsetLength = typeof args[1] === "number" && typeof args[2] === "number";
    const addressIndex = hasOffsetLength ? 4 : 2;
    const target = typeof args[addressIndex] === "string" ? args[addressIndex] : undefined;

    const rejectBlocked = () => {
      if (counters) counters.blockedSends++;

      const error = Object.assign(
        torrentError("Conexão bloqueada por política de segurança", 400),
        { code: "EACCES" },
      );
      if (callback) queueMicrotask(() => callback(error));
    };

    if (target === undefined) {
      if (counters) counters.queriesSent++;
      (rawSend as (...params: unknown[]) => void)(...args);

      return;
    }

    const bare = target.replace(/^\[|\]$/g, "");
    const ipVersion = isIP(bare);
    if (ipVersion) {
      if (ipVersion !== 4 || !publicAddress(bare)) {
        rejectBlocked();

        return;
      }

      if (counters) counters.queriesSent++;
      (rawSend as (...params: unknown[]) => void)(...args);

      return;
    }

    void resolvePublicHost(bare, resolver, 4).then((resolved) => {
      if (!resolved.ok) {
        rejectBlocked();

        return;
      }

      const pinnedArgs = [...args];
      pinnedArgs[addressIndex] = resolved.address;
      if (counters) counters.queriesSent++;
      (rawSend as (...params: unknown[]) => void)(...pinnedArgs);
    });
  }) as Socket["send"];

  return socket;
}

/**
 * Resolve DHT bootstrap hosts to verified public IPv4 addresses.
 * Prevents `k-rpc-socket@1.11.1` from resolving AAAA (IPv6) records on a `udp4` socket.
 */
export async function resolveDhtBootstrapNodes(
  resolver: DnsResolver = dnsLookup,
  hosts: ReadonlyArray<readonly [string, number]> = DEFAULT_DHT_BOOTSTRAP_HOSTS,
): Promise<string[]> {
  const results: string[] = [];
  const seen = new Set<string>();

  await Promise.all(
    hosts.map(async ([host, port]) => {
      try {
        const records = await resolver(host, { all: true, family: 4 });

        for (const record of records) {
          if (publicAddress(record.address)) {
            const entry = `${record.address}:${port}`;
            if (!seen.has(entry)) {
              seen.add(entry);
              results.push(entry);
            }
          }
        }
      } catch {
        // Individual bootstrap DNS failure is tolerated; remaining servers still bootstrap DHT.
      }
    }),
  );

  return results;
}

type InternalDht = {
  on?: (event: string, listener: (...args: unknown[]) => void) => void;
  address?: () => { port: number } | null;
  toJSON?: () => { nodes?: unknown[] };
  lookup?: (infoHash: Buffer | string, cb?: () => void) => void;
};

/**
 * Shared persistent WebTorrent + DHT runtime for the backend lifecycle.
 * Reuses a warm DHT routing table across metadata() and open() calls while isolating
 * and destroying individual torrents when each operation ends.
 */
export class SharedTorrentRuntime {
  private client?: Client;
  private initPromise?: Promise<Client>;
  private destroyed = false;
  private dhtFailure?: Error;
  private bootstrapRetryTimer?: ReturnType<typeof setInterval>;
  private readonly counters = { queriesSent: 0, responsesReceived: 0, blockedSends: 0 };
  private diagnostics: DhtDiagnostics = {
    listeningPort: null,
    bootstrapResolved: [],
    bootstrapStartedAtMs: 0,
    bootstrapReadyMs: null,
    nodesDiscovered: 0,
    routingTableSize: 0,
    peersDiscovered: 0,
    queriesSent: 0,
    responsesReceived: 0,
    blockedSends: 0,
    lastError: null,
  };

  constructor(private readonly logger: TorrentLogger = noopTorrentLogger) {}

  async initialize(): Promise<Client> {
    if (this.destroyed) throw torrentError("Runtime torrent encerrado", 503);
    if (this.client && !this.client.destroyed) return this.client;
    if (this.initPromise) return this.initPromise;

    this.initPromise = this.createSharedClient().finally(() => {
      this.initPromise = undefined;
    });

    return this.initPromise;
  }

  private async createSharedClient(): Promise<Client> {
    const { default: WebTorrent } = await import("webtorrent");
    const bootstrap = await resolveDhtBootstrapNodes();
    if (this.destroyed) throw torrentError("Runtime torrent encerrado", 503);

    const proxyOpts = createSafeTrackerAgents();
    const dhtSocket = createPublicUdpSocket(undefined, this.counters);
    const startedAt = performance.now();

    this.dhtFailure = undefined;
    this.diagnostics = {
      listeningPort: null,
      bootstrapResolved: bootstrap,
      bootstrapStartedAtMs: startedAt,
      bootstrapReadyMs: null,
      nodesDiscovered: 0,
      routingTableSize: 0,
      peersDiscovered: 0,
      queriesSent: 0,
      responsesReceived: 0,
      blockedSends: 0,
      lastError: null,
    };

    const client = new WebTorrent({
      maxConns: TORRENT_LIMITS.maxPeers,
      dht: { bootstrap: bootstrap.length ? bootstrap : true, socket: dhtSocket },
      lsd: false,
      utPex: true,
      natUpnp: false,
      natPmp: false,
      webSeeds: false,
      utp: false,
      tracker: { http: true, ws: true, udp: true, proxyOpts },
      seedOutgoingConnections: false,
      downloadLimit: TORRENT_LIMITS.downloadBytesPerSecond,
      uploadLimit: TORRENT_LIMITS.uploadBytesPerSecond,
    });
    client.blocked = { contains: (address: string) => !publicAddress(address) };
    client.on("error", (error) => {
      this.logger.error({ err: error }, "shared torrent client error");
    });

    const dht = Reflect.get(client, "dht") as InternalDht | undefined;
    dht?.on?.("listening", () => {
      this.diagnostics.listeningPort = dht.address?.()?.port ?? null;
      this.logger.info?.(
        { port: this.diagnostics.listeningPort, bootstrapCount: bootstrap.length },
        "torrent DHT socket listening",
      );
    });
    dht?.on?.("node", () => {
      this.diagnostics.nodesDiscovered++;
      this.diagnostics.routingTableSize = dht.toJSON?.().nodes?.length ?? 0;
    });
    dht?.on?.("peer", () => {
      this.diagnostics.peersDiscovered++;
    });
    dht?.on?.("ready", () => {
      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      this.diagnostics.bootstrapReadyMs ??= Math.round(performance.now() - startedAt);
      this.logger.info?.(
        {
          bootstrapReadyMs: this.diagnostics.bootstrapReadyMs,
          routingTableSize: tableSize,
          nodesDiscovered: this.diagnostics.nodesDiscovered,
        },
        "torrent DHT bootstrap cycle completed",
      );
    });
    dht?.on?.("warning", (warning) => {
      this.logger.debug?.({ err: warning }, "torrent DHT warning");
    });
    dht?.on?.("error", (err) => {
      this.dhtFailure = err instanceof Error ? err : new Error(String(err));
      this.diagnostics.lastError = this.dhtFailure.message;
      this.logger.warn({ err: this.dhtFailure }, "torrent DHT error");
    });

    // Periodically probe a random DHT target while routing table is sparse so a single offline
    // node near our own nodeId never stalls bootstrap.
    this.bootstrapRetryTimer = setInterval(() => {
      if (!this.client || this.client.destroyed) return;

      const tableSize = dht?.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      if (tableSize < DHT_MIN_HEALTHY_NODES) dht?.lookup?.(randomBytes(20));
    }, 4_000);
    this.bootstrapRetryTimer.unref();

    this.client = client;

    return client;
  }

  async ensureDhtWarm(maxWaitMs = 5_000): Promise<void> {
    const client = await this.initialize();
    const dht = Reflect.get(client, "dht") as InternalDht | undefined;
    if (!dht) return;

    const deadline = performance.now() + maxWaitMs;

    while (performance.now() < deadline && !client.destroyed) {
      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      if (tableSize >= DHT_MIN_HEALTHY_NODES) return;
      dht.lookup?.(randomBytes(20));
      await new Promise((resolve) => setTimeout(resolve, 1_500));
    }
  }

  stats(): DhtDiagnostics {
    const dht = this.client
      ? (Reflect.get(this.client, "dht") as InternalDht | undefined)
      : undefined;

    return {
      ...this.diagnostics,
      routingTableSize: dht?.toJSON?.().nodes?.length ?? this.diagnostics.routingTableSize,
      queriesSent: this.counters.queriesSent,
      responsesReceived: this.counters.responsesReceived,
      blockedSends: this.counters.blockedSends,
    };
  }

  error(): Error | undefined {
    return this.dhtFailure;
  }

  createFactory(): ClientFactory {
    return async (input, signal) => {
      const resolved = await resolveMagnetSources(input);
      signal?.throwIfAborted();

      const client = await this.initialize();
      signal?.throwIfAborted();

      return {
        client,
        shared: true,
        magnet: resolved.magnet,
        metadataSources: resolved.metadataSources,
        trackers: resolved.trackers,
        peers: resolved.peers,
        dhtError: () => this.error(),
        dhtStats: () => this.stats(),
        ensureDhtReady: () => this.ensureDhtWarm(),
      };
    };
  }

  async destroy(): Promise<void> {
    this.destroyed = true;
    if (this.bootstrapRetryTimer) {
      clearInterval(this.bootstrapRetryTimer);
      this.bootstrapRetryTimer = undefined;
    }

    if (this.initPromise) await this.initPromise.catch(() => {});

    const active = this.client;
    this.client = undefined;
    if (active && !active.destroyed) await destroyClient(active);
  }
}

export const secureClient: ClientFactory = async (input, signal) => {
  const resolved = await resolveMagnetSources(input);
  signal?.throwIfAborted();

  const { default: WebTorrent } = await import("webtorrent");
  const bootstrap = await resolveDhtBootstrapNodes();
  const proxyOpts = createSafeTrackerAgents();
  const dhtSocket = createPublicUdpSocket();
  const client = new WebTorrent({
    maxConns: TORRENT_LIMITS.maxPeers,
    dht: { bootstrap: bootstrap.length ? bootstrap : true, socket: dhtSocket },
    lsd: false,
    utPex: true,
    natUpnp: false,
    natPmp: false,
    webSeeds: false,
    utp: false,
    tracker: { http: true, ws: true, udp: true, proxyOpts },
    seedOutgoingConnections: false,
    downloadLimit: TORRENT_LIMITS.downloadBytesPerSecond,
    uploadLimit: TORRENT_LIMITS.uploadBytesPerSecond,
  });
  client.blocked = { contains: (address: string) => !publicAddress(address) };

  let dhtFailure: Error | undefined;
  const dht = Reflect.get(client, "dht") as InternalDht | undefined;
  dht?.on?.("error", (err) => {
    dhtFailure = err instanceof Error ? err : new Error(String(err));
  });

  return {
    client,
    magnet: resolved.magnet,
    metadataSources: resolved.metadataSources,
    trackers: resolved.trackers,
    peers: resolved.peers,
    dhtError: () => dhtFailure,
  };
};

/** Remove and destroy a single torrent from a (possibly shared) WebTorrent client. */
export async function removeTorrent(client: Client, torrent: Torrent): Promise<void> {
  if (torrent.destroyed) return;
  await new Promise<void>((resolve) => {
    try {
      void client.remove(torrent, { destroyStore: true }, () => resolve());
    } catch {
      torrent.destroy({ destroyStore: true }, () => resolve());
    }
  });
}

/** Pinned WebTorrent 3.0.21 adapter: its bitfield must forget LRU-evicted pieces. */
export function invalidatePiece(torrent: Torrent, index: number) {
  if (torrent.destroyed || !torrent.bitfield?.get(index)) return;

  const invalidate = Reflect.get(torrent, "_markUnverified") as unknown;
  if (typeof invalidate !== "function")
    throw new Error("WebTorrent incompatível com descarte de chunks");
  (invalidate as (index: number) => void).call(torrent, index);
  Reflect.set(torrent, "done", false);
}

export function destroyClient(client: Client) {
  return new Promise<void>((resolve) => client.destroy(() => resolve()));
}

/** Bound BEP-9 metadata before the SDK allocates its receive buffer. No protocol is implemented here. */
export function limitMetadata(torrent: Torrent) {
  torrent.on("wire", (wire) => {
    const extension = Reflect.get(wire, "ut_metadata") as
      { onExtendedHandshake: (value: { metadata_size?: number }) => void } | undefined;
    if (!extension) return;

    const original = extension.onExtendedHandshake;
    extension.onExtendedHandshake = function (value) {
      if (
        typeof value.metadata_size === "number" &&
        value.metadata_size > TORRENT_LIMITS.metadataBytes
      ) {
        wire.destroy();

        return;
      }

      original.call(this, value);
    };
  });
}
