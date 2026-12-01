import { performance } from "node:perf_hooks";

import type { TorrentMetrics, TorrentSwarmState } from "@soundbot/shared";
import parseTorrent, { type Instance } from "parse-torrent";
import type { StoreOptions, TorrentOptions } from "webtorrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { BoundedChunkStore } from "./chunk-store.js";
import type { DhtNodeStore } from "./dht-node-repository.js";
import {
  guardMetadata,
  noopTorrentLogger,
  type TorrentLogger,
  validateTorrentMetadata,
} from "./metadata.js";
import { TorrentRegistry } from "./registry.js";
import {
  type ClientFactory,
  destroyClient,
  invalidatePiece,
  limitMetadata,
  removeTorrent,
  secureClient,
  SharedTorrentRuntime,
  type Torrent,
} from "./sdk.js";
import {
  fetchSafeMetadata,
  safeVideoFile,
  torrentError,
  validateMagnet,
  type VerifiedMetadataSource,
} from "./security.js";
import { TorrentSession, triggerSwarmRecovery } from "./session.js";

const XS_PREFETCH_TIMEOUT_MS = 5_000;

function timeoutReason(options: {
  aborted: boolean;
  hasDhtError: boolean;
  hasExplicitSources: boolean;
  dhtRoutingTableSize: number | null;
  discoveredPeers: number;
  establishedConnections: number;
  peerCount: number;
  hasTrackers: boolean;
  trackerWarnings: number;
}) {
  if (options.aborted) {
    return {
      category: "cancelled",
      error: torrentError("Resolução de metadados cancelada", 499),
    };
  }

  if (options.hasDhtError && !options.hasExplicitSources) {
    return {
      category: "dht_unavailable",
      error: torrentError(
        "DHT indisponível e nenhum tracker utilizável para descoberta de peers",
        503,
      ),
    };
  }

  if (!options.hasExplicitSources && options.dhtRoutingTableSize === 0) {
    return {
      category: "dht_bootstrap_zero_nodes",
      error: torrentError(
        "Bootstrap DHT concluído com zero nós na tabela de roteamento; não foi possível consultar peers",
        503,
      ),
    };
  }

  if (options.establishedConnections > 0 || options.peerCount > 0) {
    return {
      category: "connected_no_metadata",
      error: torrentError(
        "Conexão estabelecida com peers, porém tempo limite excedido ao receber metadados",
        504,
      ),
    };
  }

  if (options.discoveredPeers > 0) {
    return {
      category: "peers_no_connection",
      error: torrentError(
        "Peers descobertos, porém nenhuma conexão foi estabelecida (timeout na descoberta de metadados)",
        504,
      ),
    };
  }

  if (options.hasTrackers && options.trackerWarnings > 0) {
    return {
      category: "tracker_unavailable",
      error: torrentError(
        "Tracker indisponível e nenhum peer encontrado para obter metadados",
        504,
      ),
    };
  }

  if (options.dhtRoutingTableSize !== null && options.dhtRoutingTableSize > 0) {
    return {
      category: "dht_healthy_no_peers",
      error: torrentError(
        "DHT funcional, porém nenhum peer encontrado para este torrent (timeout na descoberta de metadados)",
        504,
      ),
    };
  }

  return {
    category: "no_peers",
    error: torrentError(
      "Nenhum peer encontrado para este torrent (timeout na descoberta de metadados)",
      504,
    ),
  };
}

export class TorrentEngine {
  private readonly sharedRuntime?: SharedTorrentRuntime;
  private readonly activeFactory: ClientFactory;

  constructor(
    factory: ClientFactory = secureClient,
    private readonly limits: {
      root?: string;
      cacheBytes: number;
      windowBytes: number;
      initialSeconds: number;
      aheadSeconds: number;
      stalledTimeoutMs: number;
      metadataTimeoutMs: number;
      inactivityWatchdogMs?: number;
      recoveryBackoffMs?: readonly number[];
    } = TORRENT_LIMITS,
    private readonly logger: TorrentLogger = noopTorrentLogger,
    nodeStore?: DhtNodeStore,
  ) {
    if (factory === secureClient) {
      this.sharedRuntime = new SharedTorrentRuntime(logger, { nodeStore });
      this.activeFactory = this.sharedRuntime.createFactory();
    } else {
      this.activeFactory = factory;
    }
  }

  async initialize(): Promise<void> {
    if (this.sharedRuntime) await this.sharedRuntime.initialize();
  }

  async destroy(): Promise<void> {
    await this.sharedRuntime?.destroy();
  }

  dhtStats() {
    return this.sharedRuntime?.stats();
  }

  private logResolvedMetadata(data: {
    infoHash: string;
    mechanisms: string[];
    firstPeerMs: number | undefined;
    firstConnectionMs: number | undefined;
    metadataRetrievalMs: number;
    peers: number;
    uniquePeers: number;
    peersBySource: { dht: number; tracker: number; pex: number; manual: number };
    blockedPeers: number;
    connectionAttempts: { tcp: number; utp: number };
    establishedConnections: number;
    dht: ReturnType<SharedTorrentRuntime["stats"]> | undefined;
    isPrivate: boolean;
  }) {
    const dht = data.dht;
    const dhtFields = dht
      ? {
          dhtMode: dht.bootstrapMode,
          dhtState: dht.bootstrapState,
          dhtNodes: dht.availableNodes,
          dhtKnownNodes: dht.knownNodes,
          dhtRestoredNodes: dht.restoredNodes,
          dhtDiscoveredNodes: dht.discoveredNodes,
          dhtPeerPortNodes: dht.peerPortNodes,
          dhtDiscardedNodes: dht.discardedNodes,
          dhtFirstNodeMs: dht.firstNodeMs,
          dhtRecoveryAttempts: dht.bootstrapRecoveryAttempts,
        }
      : {};
    this.logger.info?.(
      {
        infoHash: data.infoHash,
        mechanisms: data.mechanisms,
        peerDiscoveryMs: data.firstPeerMs !== undefined ? Math.round(data.firstPeerMs) : null,
        firstConnectionMs:
          data.firstConnectionMs !== undefined ? Math.round(data.firstConnectionMs) : null,
        metadataRetrievalMs: data.metadataRetrievalMs,
        peers: data.peers,
        uniquePeers: data.uniquePeers,
        peersBySource: data.peersBySource,
        blockedPeers: data.blockedPeers,
        connectionAttempts: data.connectionAttempts,
        establishedConnections: data.establishedConnections,
        ...dhtFields,
        private: data.isPrivate,
      },
      "torrent peers and metadata resolved",
    );
  }

  private async prefetchMetadata(
    sources: VerifiedMetadataSource[],
    expectedHash: string,
    announce: string[],
    peerAddresses: string[],
    signal: AbortSignal,
  ): Promise<Instance | undefined> {
    for (const source of sources) {
      if (signal.aborted) return undefined;
      try {
        const xsSignal = AbortSignal.any([signal, AbortSignal.timeout(XS_PREFETCH_TIMEOUT_MS)]);
        const buffer = await fetchSafeMetadata(source.url, { signal: xsSignal });
        const parsed = validateTorrentMetadata(
          await parseTorrent(buffer),
          expectedHash,
          this.limits.cacheBytes,
        );
        Object.assign(parsed, {
          announce: [...announce],
          urlList: [],
          peerAddresses: [...peerAddresses],
        });
        delete parsed.xs;
        delete (parsed as Record<string, unknown>).as;
        delete (parsed as Record<string, unknown>).ws;

        return parsed;
      } catch (error) {
        this.logger.warn(
          { err: error, infoHash: expectedHash },
          "torrent xs metadata source discarded; falling back to remaining sources",
        );
      }
    }

    return undefined;
  }

  private async prepareShared(
    client: Awaited<ReturnType<ClientFactory>>["client"],
    infoHash: string,
    hasExplicitSources: boolean,
    operation: AbortSignal,
    ensureDhtReady?: (signal?: AbortSignal) => Promise<void>,
  ) {
    // Never block torrent registration or playback waiting for an arbitrary DHT node count;
    // warm DHT opportunistically in parallel while client.add() begins discovering peers immediately.
    if (!hasExplicitSources && ensureDhtReady) {
      void ensureDhtReady(operation).catch(() => {});
    }

    const existing = (await client.get(infoHash)) as Torrent | null;
    if (existing) await removeTorrent(client, existing);
  }

  async connect(input: string, signal?: AbortSignal, onMetrics?: (value: TorrentMetrics) => void) {
    const parsed = await validateMagnet(input);
    const operation = AbortSignal.any([
      AbortSignal.timeout(this.limits.metadataTimeoutMs),
      ...(signal ? [signal] : []),
    ]);
    const registration = await new TorrentRegistry(this.limits.root).create();
    let bundle: Awaited<ReturnType<ClientFactory>>;
    try {
      bundle = await this.activeFactory(parsed.magnet, operation);
    } catch (error) {
      this.logger.warn(
        { err: error, infoHash: parsed.infoHash },
        "torrent client initialization failed",
      );
      await registration.close();
      throw error;
    }

    const {
      client,
      shared = false,
      magnet,
      metadataSources = [],
      trackers = [],
      peers = [],
      dhtError,
      dhtStats,
      ensureDhtReady,
      onPeerPort,
    } = bundle;
    let cache: BoundedChunkStore | undefined;
    const limits = this.limits;
    class SessionStore extends BoundedChunkStore {
      constructor(size: number, options: StoreOptions) {
        super(size, {
          length: options.length,
          limitBytes: limits.cacheBytes,
          onEvict: (index) => invalidatePiece(options.torrent as Torrent, index),
        });
        cache = this;
      }
    }

    let addedTorrent: Torrent | undefined;
    try {
      if (shared) {
        await this.prepareShared(
          client,
          parsed.infoHash,
          Boolean(trackers.length || peers.length),
          operation,
          ensureDhtReady,
        );
      }

      const prefetched = metadataSources.length
        ? await this.prefetchMetadata(metadataSources, parsed.infoHash, trackers, peers, operation)
        : undefined;
      const torrentId = prefetched ?? magnet;

      const connectStartMs = performance.now();
      const discoveryMechanisms = new Set<string>();
      const uniquePeers = new Set<string>();
      const peersBySource = { dht: 0, tracker: 0, pex: 0, manual: peers.length };
      const connectionAttempts = { tcp: 0, utp: 0 };
      let firstPeerMs: number | undefined;
      let firstConnectionMs: number | undefined;
      let establishedConnections = 0;
      let blockedPeers = 0;
      if (prefetched) discoveryMechanisms.add("xs");

      const torrent = await new Promise<Torrent>((resolve, reject) => {
        let settled = false;
        let trackerWarnings = 0;
        let lastUsefulProgressAt = performance.now();
        let lastRecoveryAt = 0;
        let recoveryAttempts = 0;
        let swarmStatus: TorrentSwarmState = "resolving_metadata";
        const activeRef: { current?: Torrent } = {};
        const emitPreparationMetrics = () => {
          if (!onMetrics || settled) return;
          onMetrics({
            peers: activeRef.current?.numPeers ?? 0,
            downloadBytesPerSecond: activeRef.current?.downloadSpeed ?? 0,
            receivedBytes: activeRef.current?.received ?? 0,
            bufferBytes: 0,
            bufferSeconds: null,
            temporaryBytes: registration.bytes,
            cacheBytes: cache?.bytes ?? 0,
            swarm: swarmStatus,
          });
        };

        const markUsefulProgress = (nextState: TorrentSwarmState) => {
          lastUsefulProgressAt = performance.now();
          recoveryAttempts = 0;
          if (swarmStatus !== nextState) {
            swarmStatus = nextState;
            emitPreparationMetrics();
          }
        };

        const watchdogMs = this.limits.inactivityWatchdogMs ?? TORRENT_LIMITS.inactivityWatchdogMs;
        const recoveryBackoffs = this.limits.recoveryBackoffMs ?? TORRENT_LIMITS.recoveryBackoffMs;
        const watchdogTimer = setInterval(() => {
          if (settled || !activeRef.current || activeRef.current.destroyed) return;

          const now = performance.now();
          if (now - lastUsefulProgressAt < watchdogMs) {
            emitPreparationMetrics();

            return;
          }

          const backoff =
            recoveryBackoffs[
              Math.min(recoveryAttempts, Math.max(0, recoveryBackoffs.length - 1))
            ] ?? watchdogMs;
          if (lastRecoveryAt > 0 && now - lastRecoveryAt < backoff) {
            emitPreparationMetrics();

            return;
          }

          lastRecoveryAt = now;
          recoveryAttempts++;
          swarmStatus = recoveryAttempts >= 2 ? "temporarily_unavailable" : "recovering";
          this.logger.info?.(
            {
              infoHash: parsed.infoHash,
              recoveryAttempt: recoveryAttempts,
              peers: activeRef.current.numPeers,
              uniquePeers: uniquePeers.size,
              swarmStatus,
            },
            "torrent preparation inactivity watchdog triggered non-fatal recovery",
          );
          triggerSwarmRecovery(client, activeRef.current);
          emitPreparationMetrics();
        }, 1_000);
        watchdogTimer.unref();

        const finishReject = (error: Error) => {
          if (settled) return;
          settled = true;
          cleanup();
          reject(error);
        };

        const abort = () => {
          const peerCount = activeRef.current?.numPeers ?? 0;
          const dht = dhtStats?.();
          const { category, error: reason } = timeoutReason({
            aborted: Boolean(signal?.aborted),
            hasDhtError: Boolean(dhtError?.()),
            hasExplicitSources: Boolean(trackers.length || peers.length),
            dhtRoutingTableSize: dht ? dht.routingTableSize : null,
            discoveredPeers: uniquePeers.size,
            establishedConnections,
            peerCount,
            hasTrackers: trackers.length > 0,
            trackerWarnings,
          });
          this.logger.warn(
            {
              err: reason,
              failureCategory: category,
              infoHash: parsed.infoHash,
              peers: peerCount,
              uniquePeers: uniquePeers.size,
              peersBySource,
              blockedPeers,
              connectionAttempts,
              establishedConnections,
              peerDiscoveryMs: firstPeerMs !== undefined ? Math.round(firstPeerMs) : null,
              firstConnectionMs:
                firstConnectionMs !== undefined ? Math.round(firstConnectionMs) : null,
              trackerWarnings,
              mechanisms: [...discoveryMechanisms],
              dht,
              elapsedMs: Math.round(performance.now() - connectStartMs),
            },
            "torrent metadata resolution aborted or timed out",
          );
          finishReject(reason);
        };

        const failure = (error: unknown) => {
          const cause =
            error instanceof Error ? error : new Error("Não foi possível conectar ao torrent");
          this.logger.error({ err: cause, infoHash: parsed.infoHash }, "torrent client error");
          finishReject(torrentError(cause.message || "Não foi possível conectar ao torrent", 502));
        };

        function cleanup() {
          clearInterval(watchdogTimer);
          operation.removeEventListener("abort", abort);
          if (!shared) client.removeListener("error", failure);
        }

        if (!shared) client.on("error", failure);
        operation.addEventListener("abort", abort, { once: true });
        emitPreparationMetrics();

        const active = client.add(
          torrentId,
          {
            store: SessionStore as unknown as NonNullable<TorrentOptions["store"]>,
            storeCacheSlots: 0,
            deselect: true,
            destroyStoreOnDestroy: true,
          },
          (readyTorrent) => {
            if (settled) return;
            settled = true;
            cleanup();

            const metadataRetrievalMs = Math.round(performance.now() - connectStartMs);
            const dht = dhtStats?.();
            if (!discoveryMechanisms.size && (dht?.peersDiscovered ?? 0) > 0)
              discoveryMechanisms.add("dht");
            this.logResolvedMetadata({
              infoHash: parsed.infoHash,
              mechanisms: [...discoveryMechanisms],
              firstPeerMs,
              firstConnectionMs,
              metadataRetrievalMs,
              peers: readyTorrent.numPeers,
              uniquePeers: uniquePeers.size,
              peersBySource,
              blockedPeers,
              connectionAttempts,
              establishedConnections,
              dht,
              isPrivate: Boolean(Reflect.get(readyTorrent, "private")),
            });
            resolve(readyTorrent as Torrent);
          },
        ) as Torrent;
        activeRef.current = active;
        addedTorrent = active;

        let discoveryAttached = false;
        const attachDiscovery = () => {
          if (discoveryAttached) return;

          const discovery = Reflect.get(active, "discovery") as
            | { on?: (event: string, cb: (peer: unknown, source: unknown) => void) => void }
            | undefined;
          if (!discovery?.on) return;
          discoveryAttached = true;
          discovery.on("peer", (_peer, source) => {
            if (source === "dht") {
              peersBySource.dht++;
              discoveryMechanisms.add("dht");
            } else if (source === "tracker") {
              peersBySource.tracker++;
              discoveryMechanisms.add("tracker");
            }
          });
        };

        attachDiscovery();
        active.once("infoHash", attachDiscovery);

        if (peers.length) discoveryMechanisms.add("manual");
        active.on("dhtAnnounce", () => {
          discoveryMechanisms.add("dht");
        });
        active.on("trackerAnnounce", () => {
          discoveryMechanisms.add("tracker");
        });
        active.on("peer", (peer: unknown) => {
          firstPeerMs ??= performance.now() - connectStartMs;

          const isNew = typeof peer === "string" && !uniquePeers.has(peer);
          if (typeof peer === "string") uniquePeers.add(peer);
          if (client.utp) connectionAttempts.utp++;
          else connectionAttempts.tcp++;
          if (isNew && establishedConnections === 0) markUsefulProgress("connecting");
        });
        active.on("blockedPeer", () => {
          blockedPeers++;
        });
        active.on("wire", (wire) => {
          firstPeerMs ??= performance.now() - connectStartMs;
          firstConnectionMs ??= performance.now() - connectStartMs;
          establishedConnections++;
          markUsefulProgress("resolving_metadata");

          const remoteAddress = Reflect.get(wire, "remoteAddress") as string | undefined;
          if (typeof wire.on === "function") {
            wire.on("port", (port: unknown) => {
              if (remoteAddress && typeof port === "number") onPeerPort?.(remoteAddress, port);
            });
          }

          const utPex = Reflect.get(wire, "ut_pex") as
            { on?: (event: string, cb: () => void) => void } | undefined;
          utPex?.on?.("peer", () => {
            discoveryMechanisms.add("pex");
            peersBySource.pex++;
          });
        });

        active.on("error", failure);
        active.on("warning", (warning) => {
          trackerWarnings++;
          this.logger.debug?.({ err: warning, infoHash: parsed.infoHash }, "torrent warning");
        });
        guardMetadata(
          active,
          parsed.infoHash,
          this.limits.cacheBytes,
          (validationError) => finishReject(validationError),
          this.logger,
        );
        limitMetadata(active);
        if (operation.aborted) abort();
      });

      if (!shared) {
        client.on("error", (error) => {
          this.logger.error(
            { err: error, infoHash: parsed.infoHash },
            "torrent runtime client error",
          );
        });
      }

      if (!cache) throw torrentError("Armazenamento temporário de chunks não inicializado", 500);

      validateTorrentMetadata(
        {
          infoHash: torrent.infoHash,
          length: torrent.length,
          pieceLength: torrent.pieceLength,
          pieces: torrent.pieces,
          files: torrent.files,
        },
        parsed.infoHash,
        this.limits.cacheBytes,
      );

      const release = async () => {
        if (shared) await removeTorrent(client, torrent);
        else await destroyClient(client);
      };

      return { client, torrent, cache, registration, release };
    } catch (error) {
      if (shared) {
        if (addedTorrent) await removeTorrent(client, addedTorrent);
      } else {
        await destroyClient(client);
      }

      await registration.close();
      throw error;
    }
  }

  async metadata(magnet: string, signal?: AbortSignal) {
    const connection = await this.connect(magnet, signal);
    try {
      return {
        infoHash: connection.torrent.infoHash,
        name: connection.torrent.name,
        totalBytes: connection.torrent.length,
        peers: connection.torrent.numPeers,
        files: connection.torrent.files
          .map((file, index) => ({
            index,
            name: file.name,
            path: file.path,
            sizeBytes: file.length,
          }))
          .filter((file) => safeVideoFile(file.path) && file.sizeBytes > 0),
      };
    } finally {
      await connection.release();
      await connection.registration.close();
    }
  }

  async open(
    magnet: string,
    index: number,
    expected: { path: string; sizeBytes: number },
    signal?: AbortSignal,
    onMetrics?: (value: TorrentMetrics) => void,
  ) {
    const connection = await this.connect(magnet, signal, onMetrics);
    let resolvedIndex = index;
    let file = index >= 0 ? connection.torrent.files[index] : undefined;

    // Deferred file selection when torrent was registered with declared/incomplete metadata.
    if (index < 0 || !expected.path) {
      const candidates = connection.torrent.files
        .map((entry, idx) => ({ entry, idx }))
        .filter(({ entry }) => safeVideoFile(entry.path) && entry.length > 0)
        .sort((a, b) => b.entry.length - a.entry.length);
      if (!candidates.length) {
        await connection.release();
        await connection.registration.close();
        throw torrentError("Torrent sem arquivos de vídeo compatíveis", 422);
      }

      resolvedIndex = candidates[0]!.idx;
      file = candidates[0]!.entry;
    } else if (
      !file ||
      !safeVideoFile(file.path) ||
      file.path !== expected.path ||
      file.length !== expected.sizeBytes
    ) {
      await connection.release();
      await connection.registration.close();
      throw torrentError("Arquivo selecionado indisponível ou inválido");
    }

    const session = new TorrentSession(
      connection.client,
      connection.torrent,
      connection.cache,
      file,
      this.limits,
      connection.registration,
      connection.release,
      {
        index: resolvedIndex,
        name: file.name,
        path: file.path,
        sizeBytes: file.length,
      },
    );
    try {
      return await session.listen();
    } catch (error) {
      await session.close();
      throw error;
    }
  }
}
