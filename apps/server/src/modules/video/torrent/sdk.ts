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

import { TORRENT_DHT, TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import {
  type DhtNodeStore,
  parsePublicIpv4Node,
  type PublicDhtNode,
} from "./dht-node-repository.js";
import { noopTorrentLogger, type TorrentLogger } from "./metadata.js";
import {
  type DnsResolver,
  publicAddress,
  resolveMagnetSources,
  resolvePublicHost,
  torrentError,
  type VerifiedMetadataSource,
} from "./security.js";

export { parsePublicIpv4Node, type PublicDhtNode } from "./dht-node-repository.js";

const DEFAULT_DHT_BOOTSTRAP_HOSTS: ReadonlyArray<readonly [string, number]> = [
  ["dht.transmissionbt.com", 6881],
  ["dht.libtorrent.org", 25401],
  ["router.bittorrent.com", 6881],
  ["router.utorrent.com", 6881],
  ["dht.aelitis.com", 6881],
];

export type DhtBootstrapState =
  "idle" | "bootstrapping" | "recovering" | "ready" | "degraded" | "unavailable";

export type DhtBootstrapMode = "idle" | "persisted" | "bootstrap" | "contingency";

export type DhtDiagnostics = {
  bootstrapMode: DhtBootstrapMode;
  bootstrapState: DhtBootstrapState;
  listeningPort: number | null;
  bootstrapResolved: string[];
  knownNodes: number;
  restoredNodes: number;
  discoveredNodes: number;
  peerPortNodes: number;
  discardedNodes: number;
  availableNodes: number;
  routingTableSize: number;
  contingencyBootstrapActivations: number;
  bootstrapStartedAtMs: number;
  firstNodeMs: number | null;
  bootstrapReadyMs: number | null;
  bootstrapRecoveryAttempts: number;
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
  ensureDhtReady?: (signal?: AbortSignal) => Promise<void>;
  onPeerPort?: (host: string, port: number) => void;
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
  let closed = false;

  socket.once("close", () => {
    closed = true;
  });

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

    const failSend = (error: Error) => {
      if (callback) queueMicrotask(() => callback(error));
    };

    const rejectBlocked = () => {
      if (counters) counters.blockedSends++;

      const error = Object.assign(
        torrentError("Conexão bloqueada por política de segurança", 400),
        { code: "EACCES" },
      );
      failSend(error);
    };

    const forwardSend = (params: unknown[]) => {
      if (closed) {
        failSend(new Error("UDP socket closed"));

        return;
      }

      if (counters) counters.queriesSent++;
      try {
        (rawSend as (...sendParams: unknown[]) => void)(...params);
      } catch (error) {
        failSend(error instanceof Error ? error : new Error(String(error)));
      }
    };

    if (target === undefined) {
      forwardSend(args);

      return;
    }

    const bare = target.replace(/^\[|\]$/g, "");
    const ipVersion = isIP(bare);
    if (ipVersion) {
      if (ipVersion !== 4 || !publicAddress(bare)) {
        rejectBlocked();

        return;
      }

      forwardSend(args);

      return;
    }

    void resolvePublicHost(bare, resolver, 4).then(
      (resolved) => {
        if (!resolved.ok) {
          rejectBlocked();

          return;
        }

        const pinnedArgs = [...args];
        pinnedArgs[addressIndex] = resolved.address;
        forwardSend(pinnedArgs);
      },
      (error: unknown) => {
        failSend(error instanceof Error ? error : new Error(String(error)));
      },
    );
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
  addNode?: (node: { host: string; port: number }) => void;
};

export type SharedTorrentRuntimeOptions = {
  nodeStore?: DhtNodeStore;
  bootstrapHosts?: ReadonlyArray<readonly [string, number]>;
  resolver?: DnsResolver;
};

function abortableDelay(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.resolve();

  return new Promise((resolve) => {
    const onAbort = () => {
      clearTimeout(timer);
      resolve();
    };

    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);

    timer.unref();
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

/**
 * Shared persistent WebTorrent + DHT runtime for the backend lifecycle.
 * Implements Tixati's self-sustaining DHT strategy:
 * - Persists verified public IPv4 DHT nodes in SQLite and restores them on startup.
 * - Uses public bootstrap servers only as contingency when persisted nodes are insufficient/stale.
 * - Continuously refreshes the routing table, prunes old/invalid nodes, and ingests BEP 5 PORT nodes.
 */
export class SharedTorrentRuntime {
  private client?: Client;
  private initPromise?: Promise<Client>;
  private warmPromise?: Promise<void>;
  private contingencyPromise?: Promise<void>;
  private destroyed = false;
  private dhtFailure?: Error;
  private recoveryTimer?: ReturnType<typeof setTimeout>;
  private contingencyTimer?: ReturnType<typeof setTimeout>;
  private refreshTimer?: ReturnType<typeof setInterval>;
  private persistTimer?: ReturnType<typeof setInterval>;
  private recoveryAttempt = 0;
  private hasPersistedOnce = false;
  private readonly nodeStore?: DhtNodeStore;
  private readonly bootstrapHosts: ReadonlyArray<readonly [string, number]>;
  private readonly resolver?: DnsResolver;
  private readonly counters = { queriesSent: 0, responsesReceived: 0, blockedSends: 0 };
  private diagnostics: DhtDiagnostics = {
    bootstrapMode: "idle",
    bootstrapState: "idle",
    listeningPort: null,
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
    bootstrapReadyMs: null,
    bootstrapRecoveryAttempts: 0,
    peersDiscovered: 0,
    queriesSent: 0,
    responsesReceived: 0,
    blockedSends: 0,
    lastError: null,
  };

  constructor(
    private readonly logger: TorrentLogger = noopTorrentLogger,
    options: SharedTorrentRuntimeOptions = {},
  ) {
    this.nodeStore = options.nodeStore;
    this.bootstrapHosts = options.bootstrapHosts ?? DEFAULT_DHT_BOOTSTRAP_HOSTS;
    this.resolver = options.resolver;
  }

  private clearTimers() {
    if (this.recoveryTimer) {
      clearTimeout(this.recoveryTimer);
      this.recoveryTimer = undefined;
    }

    if (this.contingencyTimer) {
      clearTimeout(this.contingencyTimer);
      this.contingencyTimer = undefined;
    }

    if (this.refreshTimer) {
      clearInterval(this.refreshTimer);
      this.refreshTimer = undefined;
    }

    if (this.persistTimer) {
      clearInterval(this.persistTimer);
      this.persistTimer = undefined;
    }
  }

  async initialize(): Promise<Client> {
    if (this.destroyed) throw torrentError("Runtime torrent encerrado", 503);
    if (this.client && !this.client.destroyed) return this.client;
    if (this.client?.destroyed) {
      this.logger.warn({}, "shared torrent client was destroyed unexpectedly; recreating runtime");
      this.clearTimers();
      this.client = undefined;
    }

    if (this.initPromise) return this.initPromise;

    this.initPromise = this.createSharedClient().finally(() => {
      this.initPromise = undefined;
    });

    return this.initPromise;
  }

  /** Persist active verified DHT routing-table nodes into SQLite and prune stale/invalid rows. */
  persistNodes(): void {
    if (!this.nodeStore || !this.client || this.client.destroyed) return;

    const dht = Reflect.get(this.client, "dht") as InternalDht | undefined;
    const nodes = dht?.toJSON?.().nodes ?? [];

    try {
      let saved = 0;
      if (nodes.length > 0) {
        const result = this.nodeStore.upsertMany(nodes, "dht");
        saved = result.saved;
        this.diagnostics.discardedNodes += result.discarded;
      }

      const pruned = this.nodeStore.prune();
      this.diagnostics.discardedNodes += pruned;
      this.diagnostics.knownNodes = this.nodeStore.count();

      if (saved > 0) {
        this.hasPersistedOnce = true;
        this.logger.debug?.(
          {
            savedNodes: saved,
            prunedNodes: pruned,
            knownNodes: this.diagnostics.knownNodes,
          },
          "persisted validated DHT routing table nodes in SQLite",
        );
      }
    } catch (error) {
      this.logger.warn({ err: error }, "failed to persist DHT routing table nodes");
    }
  }

  /** Record a BEP 5 PORT node advertised by a connected BitTorrent peer after strict IPv4 validation. */
  recordPeerPortNode(host: string, port: number): void {
    const parsed = parsePublicIpv4Node({ host, port });
    if (!parsed) {
      this.diagnostics.discardedNodes++;

      return;
    }

    this.diagnostics.peerPortNodes++;
    if (this.nodeStore) {
      try {
        this.nodeStore.upsertMany([parsed], "peer_port");
        this.diagnostics.knownNodes = this.nodeStore.count();
      } catch (error) {
        this.logger.debug?.({ err: error }, "failed to persist peer PORT DHT node");
      }
    }
  }

  /** Contingency fallback: resolve public bootstrap servers only when persisted nodes are insufficient. */
  private async activateContingencyBootstrap(dht: InternalDht, client: Client): Promise<void> {
    if (this.destroyed || client.destroyed) return;
    if (this.contingencyPromise) {
      await this.contingencyPromise;

      return;
    }

    this.contingencyPromise = (async () => {
      const resolved = this.diagnostics.bootstrapResolved.length
        ? this.diagnostics.bootstrapResolved
        : await resolveDhtBootstrapNodes(this.resolver, this.bootstrapHosts);
      if (this.destroyed || client.destroyed) return;

      this.diagnostics.bootstrapResolved = resolved;
      this.diagnostics.bootstrapMode = "contingency";
      this.diagnostics.contingencyBootstrapActivations++;
      this.logger.info?.(
        {
          bootstrapCount: resolved.length,
          activations: this.diagnostics.contingencyBootstrapActivations,
          availableNodes: dht.toJSON?.().nodes?.length ?? 0,
        },
        "activating public DHT bootstrap contingency",
      );

      for (const entry of resolved) {
        const parsed = parsePublicIpv4Node(entry);
        if (parsed) dht.addNode?.(parsed);
      }

      dht.lookup?.(randomBytes(20));
    })().finally(() => {
      this.contingencyPromise = undefined;
    });

    await this.contingencyPromise;
  }

  private scheduleRecovery(dht: InternalDht, client: Client): void {
    if (this.destroyed || client.destroyed || this.recoveryTimer) return;
    if (this.recoveryAttempt >= TORRENT_DHT.recoveryBackoffMs.length) {
      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      this.diagnostics.availableNodes = tableSize;
      this.diagnostics.bootstrapState = tableSize > 0 ? "degraded" : "unavailable";
      this.logger.warn(
        {
          routingTableSize: tableSize,
          bootstrapRecoveryAttempts: this.diagnostics.bootstrapRecoveryAttempts,
          queriesSent: this.counters.queriesSent,
          responsesReceived: this.counters.responsesReceived,
        },
        "torrent DHT bounded bootstrap recovery exhausted",
      );

      return;
    }

    const delayMs = TORRENT_DHT.recoveryBackoffMs[this.recoveryAttempt]!;
    this.diagnostics.bootstrapState = "recovering";
    this.recoveryTimer = setTimeout(() => {
      this.recoveryTimer = undefined;
      if (this.destroyed || client.destroyed) return;

      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      this.diagnostics.availableNodes = tableSize;
      if (tableSize >= TORRENT_DHT.minHealthyNodes) {
        this.diagnostics.bootstrapState = "ready";
        this.recoveryAttempt = 0;

        return;
      }

      this.recoveryAttempt++;
      this.diagnostics.bootstrapRecoveryAttempts++;
      this.logger.debug?.(
        {
          attempt: this.recoveryAttempt,
          maxAttempts: TORRENT_DHT.recoveryBackoffMs.length,
          routingTableSize: tableSize,
        },
        "running bounded DHT bootstrap recovery",
      );

      if (tableSize === 0) {
        void this.activateContingencyBootstrap(dht, client).then(() => {
          this.scheduleRecovery(dht, client);
        });

        return;
      }

      dht.lookup?.(randomBytes(20));
      this.scheduleRecovery(dht, client);
    }, delayMs);
    this.recoveryTimer.unref();
  }

  private loadInitialNodes(): {
    restored: PublicDhtNode[];
    discarded: number;
    knownNodes: number;
  } {
    if (!this.nodeStore) return { restored: [], discarded: 0, knownNodes: 0 };

    try {
      const pruned = this.nodeStore.prune();
      const loaded = this.nodeStore.loadCandidates(TORRENT_DHT.maxRestoreNodes);
      if (loaded.nodes.length) this.nodeStore.markRestored(loaded.nodes);

      return {
        restored: loaded.nodes,
        discarded: pruned + loaded.discarded,
        knownNodes: this.nodeStore.count(),
      };
    } catch (error) {
      this.logger.warn({ err: error }, "failed to load persisted DHT nodes from SQLite");

      return { restored: [], discarded: 0, knownNodes: 0 };
    }
  }

  private async createSharedClient(): Promise<Client> {
    const { default: WebTorrent } = await import("webtorrent");
    const initial = this.loadInitialNodes();
    const independentBoot = initial.restored.length >= TORRENT_DHT.minPersistedForIndependentBoot;

    // Tixati strategy: when SQLite already holds enough verified nodes, boot directly from them
    // and reserve public bootstrap servers strictly as contingency.
    const bootstrapResolved = independentBoot
      ? []
      : await resolveDhtBootstrapNodes(this.resolver, this.bootstrapHosts);
    if (this.destroyed) throw torrentError("Runtime torrent encerrado", 503);

    const bootstrapSet = new Set<string>();
    const initialBootstrap: string[] = [];

    for (const node of initial.restored.slice(0, TORRENT_DHT.maxBootstrapPersistedNodes)) {
      const entry = `${node.host}:${node.port}`;
      if (!bootstrapSet.has(entry)) {
        bootstrapSet.add(entry);
        initialBootstrap.push(entry);
      }
    }

    for (const entry of bootstrapResolved) {
      if (!bootstrapSet.has(entry)) {
        bootstrapSet.add(entry);
        initialBootstrap.push(entry);
      }
    }

    const extraRestoredNodes = initial.restored.slice(
      TORRENT_DHT.maxBootstrapPersistedNodes,
      TORRENT_DHT.maxRestoreNodes,
    );

    const proxyOpts = createSafeTrackerAgents(this.resolver);
    const dhtSocket = createPublicUdpSocket(this.resolver, this.counters);
    const startedAt = performance.now();

    this.clearTimers();
    this.dhtFailure = undefined;
    this.recoveryAttempt = 0;
    this.hasPersistedOnce = false;
    this.diagnostics = {
      bootstrapMode: independentBoot ? "persisted" : "bootstrap",
      bootstrapState: "bootstrapping",
      listeningPort: null,
      bootstrapResolved,
      knownNodes: initial.knownNodes,
      restoredNodes: initial.restored.length,
      discoveredNodes: 0,
      peerPortNodes: 0,
      discardedNodes: initial.discarded,
      availableNodes: 0,
      routingTableSize: 0,
      contingencyBootstrapActivations: 0,
      bootstrapStartedAtMs: startedAt,
      firstNodeMs: null,
      bootstrapReadyMs: null,
      bootstrapRecoveryAttempts: 0,
      peersDiscovered: 0,
      queriesSent: 0,
      responsesReceived: 0,
      blockedSends: 0,
      lastError: null,
    };

    const client = new WebTorrent({
      maxConns: TORRENT_LIMITS.maxPeers,
      dht: { bootstrap: initialBootstrap.length ? initialBootstrap : true, socket: dhtSocket },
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
    if (dht) {
      this.attachDhtListeners({
        client,
        dht,
        startedAt,
        independentBoot,
        bootstrapCount: bootstrapResolved.length,
        initial,
        extraRestoredNodes,
      });
    }

    this.startMaintenanceTimers(client, dht, independentBoot);
    this.client = client;

    return client;
  }

  private attachDhtListeners(context: {
    client: Client;
    dht: InternalDht;
    startedAt: number;
    independentBoot: boolean;
    bootstrapCount: number;
    initial: { restored: PublicDhtNode[]; discarded: number; knownNodes: number };
    extraRestoredNodes: PublicDhtNode[];
  }): void {
    const { client, dht, startedAt, independentBoot, bootstrapCount, initial, extraRestoredNodes } =
      context;
    dht.on?.("listening", () => {
      this.diagnostics.listeningPort = dht.address?.()?.port ?? null;

      for (const node of extraRestoredNodes) dht.addNode?.(node);

      this.logger.info?.(
        {
          port: this.diagnostics.listeningPort,
          bootstrapMode: this.diagnostics.bootstrapMode,
          bootstrapCount,
          restoredNodes: initial.restored.length,
          knownNodes: initial.knownNodes,
          discardedNodes: initial.discarded,
        },
        "torrent DHT socket listening",
      );
    });
    dht.on?.("node", () => {
      this.diagnostics.discoveredNodes++;
      this.diagnostics.firstNodeMs ??= Math.round(performance.now() - startedAt);

      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      this.diagnostics.availableNodes = tableSize;
      if (tableSize >= TORRENT_DHT.minHealthyNodes) {
        this.diagnostics.bootstrapState = "ready";
        this.recoveryAttempt = 0;
        if (this.recoveryTimer) {
          clearTimeout(this.recoveryTimer);
          this.recoveryTimer = undefined;
        }

        if (this.contingencyTimer) {
          clearTimeout(this.contingencyTimer);
          this.contingencyTimer = undefined;
        }

        if (!this.hasPersistedOnce && this.nodeStore) this.persistNodes();
      }
    });
    dht.on?.("peer", () => {
      this.diagnostics.peersDiscovered++;
    });
    dht.on?.("ready", () => {
      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      this.diagnostics.availableNodes = tableSize;
      this.diagnostics.bootstrapReadyMs ??= Math.round(performance.now() - startedAt);
      if (tableSize >= TORRENT_DHT.minHealthyNodes) {
        this.diagnostics.bootstrapState = "ready";
      } else if (independentBoot && tableSize < TORRENT_DHT.minOperationalNodes) {
        void this.activateContingencyBootstrap(dht, client).then(() => {
          this.scheduleRecovery(dht, client);
        });
      } else {
        this.scheduleRecovery(dht, client);
      }

      this.logger.info?.(
        {
          bootstrapMode: this.diagnostics.bootstrapMode,
          bootstrapState: this.diagnostics.bootstrapState,
          bootstrapReadyMs: this.diagnostics.bootstrapReadyMs,
          firstNodeMs: this.diagnostics.firstNodeMs,
          availableNodes: tableSize,
          discoveredNodes: this.diagnostics.discoveredNodes,
          restoredNodes: this.diagnostics.restoredNodes,
          knownNodes: this.diagnostics.knownNodes,
        },
        "torrent DHT bootstrap cycle completed",
      );
    });
    dht.on?.("warning", (warning) => {
      this.logger.debug?.({ err: warning }, "torrent DHT warning");
    });
    dht.on?.("error", (err) => {
      this.dhtFailure = err instanceof Error ? err : new Error(String(err));
      this.diagnostics.lastError = this.dhtFailure.message;
      this.diagnostics.bootstrapState = "unavailable";
      this.logger.warn({ err: this.dhtFailure }, "torrent DHT error");
    });
  }

  private startMaintenanceTimers(
    client: Client,
    dht: InternalDht | undefined,
    independentBoot: boolean,
  ): void {
    if (independentBoot && dht) {
      this.contingencyTimer = setTimeout(() => {
        this.contingencyTimer = undefined;
        if (this.destroyed || client.destroyed) return;

        const tableSize = dht.toJSON?.().nodes?.length ?? 0;
        if (tableSize < TORRENT_DHT.minOperationalNodes) {
          void this.activateContingencyBootstrap(dht, client);
        }
      }, TORRENT_DHT.contingencyWaitMs);
      this.contingencyTimer.unref();
    }

    if (dht) {
      // Continuous low-rate node discovery & automatic recovery if the routing table ever empties.
      this.refreshTimer = setInterval(() => {
        if (this.destroyed || client.destroyed) return;

        const tableSize = dht.toJSON?.().nodes?.length ?? 0;
        this.diagnostics.routingTableSize = tableSize;
        this.diagnostics.availableNodes = tableSize;
        if (tableSize === 0) {
          void this.activateContingencyBootstrap(dht, client);
          this.scheduleRecovery(dht, client);
        } else if (tableSize < TORRENT_DHT.targetRoutingTableNodes) {
          dht.lookup?.(randomBytes(20));
        }
      }, TORRENT_DHT.refreshIntervalMs);
      this.refreshTimer.unref();
    }

    if (this.nodeStore) {
      this.persistTimer = setInterval(() => {
        this.persistNodes();
      }, TORRENT_DHT.persistIntervalMs);
      this.persistTimer.unref();
    }
  }

  /**
   * Single-flight warm-up guard for trackerless magnets.
   * Ensures the DHT routing table has operational nodes before querying peers, while
   * respecting per-caller AbortSignal and bounded timeouts.
   */
  async ensureDhtWarm(signal?: AbortSignal, maxWaitMs = 8_000): Promise<void> {
    signal?.throwIfAborted();

    const client = await this.initialize();
    signal?.throwIfAborted();

    const dht = Reflect.get(client, "dht") as InternalDht | undefined;
    if (!dht) return;

    const currentSize = dht.toJSON?.().nodes?.length ?? 0;
    this.diagnostics.routingTableSize = currentSize;
    this.diagnostics.availableNodes = currentSize;
    if (currentSize >= TORRENT_DHT.minHealthyNodes) {
      this.diagnostics.bootstrapState = "ready";

      return;
    }

    if (!this.warmPromise) {
      this.warmPromise = this.runSingleFlightWarmup(client, dht, maxWaitMs).finally(() => {
        this.warmPromise = undefined;
      });
    }

    if (!signal) {
      await this.warmPromise;

      return;
    }

    await Promise.race([
      this.warmPromise,
      new Promise<never>((_resolve, reject) => {
        if (signal.aborted) {
          reject(signal.reason ?? new DOMException("Aborted", "AbortError"));

          return;
        }

        const onAbort = () => reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
        signal.addEventListener("abort", onAbort, { once: true });
        void this.warmPromise?.finally(() => signal.removeEventListener("abort", onAbort));
      }),
    ]);
  }

  private async probeDht(client: Client, dht: InternalDht, tableSize: number): Promise<void> {
    if (tableSize === 0) {
      if (!this.diagnostics.bootstrapResolved.length) {
        await this.activateContingencyBootstrap(dht, client);

        return;
      }

      for (const entry of this.diagnostics.bootstrapResolved) {
        const parsed = parsePublicIpv4Node(entry);
        if (parsed) dht.addNode?.(parsed);
      }
    }

    dht.lookup?.(randomBytes(20));
  }

  private async runSingleFlightWarmup(
    client: Client,
    dht: InternalDht,
    maxWaitMs: number,
  ): Promise<void> {
    const deadline = performance.now() + maxWaitMs;
    let operationalSince: number | null = null;
    // Give persisted SQLite nodes a brief initial RTT window before triggering contingency bootstrap.
    let lastProbeAt = this.diagnostics.bootstrapMode === "persisted" ? performance.now() : 0;

    while (performance.now() < deadline && !this.destroyed && !client.destroyed) {
      const tableSize = dht.toJSON?.().nodes?.length ?? 0;
      this.diagnostics.routingTableSize = tableSize;
      this.diagnostics.availableNodes = tableSize;
      if (tableSize >= TORRENT_DHT.minHealthyNodes) {
        this.diagnostics.bootstrapState = "ready";

        return;
      }

      if (tableSize >= TORRENT_DHT.minOperationalNodes) {
        operationalSince ??= performance.now();
        if (performance.now() - operationalSince >= 1_200) {
          this.diagnostics.bootstrapState = "ready";

          return;
        }
      }

      if (performance.now() - lastProbeAt >= 1_200) {
        lastProbeAt = performance.now();
        await this.probeDht(client, dht, tableSize);
      }

      await abortableDelay(300);
    }

    const finalSize = dht.toJSON?.().nodes?.length ?? 0;
    this.diagnostics.routingTableSize = finalSize;
    this.diagnostics.availableNodes = finalSize;
    if (finalSize >= TORRENT_DHT.minHealthyNodes) this.diagnostics.bootstrapState = "ready";
    else if (finalSize >= TORRENT_DHT.minOperationalNodes)
      this.diagnostics.bootstrapState = "degraded";
    else if (finalSize === 0) this.scheduleRecovery(dht, client);
  }

  stats(): DhtDiagnostics {
    const dht = this.client
      ? (Reflect.get(this.client, "dht") as InternalDht | undefined)
      : undefined;
    const liveNodes = dht?.toJSON?.().nodes?.length ?? this.diagnostics.availableNodes;

    return {
      ...this.diagnostics,
      availableNodes: liveNodes,
      routingTableSize: liveNodes,
      knownNodes: this.nodeStore ? this.nodeStore.count() : this.diagnostics.knownNodes,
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
        ensureDhtReady: (warmSignal) => this.ensureDhtWarm(warmSignal),
        onPeerPort: (host, port) => this.recordPeerPortNode(host, port),
      };
    };
  }

  async destroy(): Promise<void> {
    this.destroyed = true;
    this.clearTimers();

    if (this.initPromise) await this.initPromise.catch(() => {});
    this.persistNodes();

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
