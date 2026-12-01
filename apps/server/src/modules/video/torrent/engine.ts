import { performance } from "node:perf_hooks";

import parseTorrent, { type Instance } from "parse-torrent";
import type { StoreOptions, TorrentOptions } from "webtorrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { BoundedChunkStore } from "./chunk-store.js";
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
import { TorrentSession } from "./session.js";

const XS_PREFETCH_TIMEOUT_MS = 5_000;

function timeoutReason(options: {
  aborted: boolean;
  hasDhtError: boolean;
  hasExplicitSources: boolean;
  peerCount: number;
  hasTrackers: boolean;
  trackerWarnings: number;
}) {
  if (options.aborted) return torrentError("Resolução de metadados cancelada", 499);
  if (options.hasDhtError && !options.hasExplicitSources)
    return torrentError(
      "DHT indisponível e nenhum tracker utilizável para descoberta de peers",
      503,
    );
  if (options.peerCount > 0)
    return torrentError("Tempo limite excedido ao receber metadados dos peers conectados", 504);
  if (options.hasTrackers && options.trackerWarnings > 0)
    return torrentError("Tracker indisponível e nenhum peer encontrado para obter metadados", 504);

  return torrentError(
    "Nenhum peer encontrado para este torrent (timeout na descoberta de metadados)",
    504,
  );
}

export class TorrentEngine {
  private readonly sharedRuntime?: SharedTorrentRuntime;
  private readonly activeFactory: ClientFactory;

  constructor(
    factory: ClientFactory = secureClient,
    private readonly limits: {
      cacheBytes: number;
      windowBytes: number;
      initialSeconds: number;
      aheadSeconds: number;
      stalledTimeoutMs: number;
      metadataTimeoutMs: number;
    } = TORRENT_LIMITS,
    private readonly logger: TorrentLogger = noopTorrentLogger,
  ) {
    if (factory === secureClient) {
      this.sharedRuntime = new SharedTorrentRuntime(logger);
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
    ensureDhtReady?: () => Promise<void>,
  ) {
    if (!hasExplicitSources && ensureDhtReady) {
      await ensureDhtReady();
      operation.throwIfAborted();
    }

    const existing = (await client.get(infoHash)) as Torrent | null;
    if (existing) await removeTorrent(client, existing);
  }

  async connect(input: string, signal?: AbortSignal) {
    const parsed = await validateMagnet(input);
    const operation = AbortSignal.any([
      AbortSignal.timeout(this.limits.metadataTimeoutMs),
      ...(signal ? [signal] : []),
    ]);
    const registration = await new TorrentRegistry().create();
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
      let firstPeerMs: number | undefined;
      let blockedPeers = 0;
      if (prefetched) discoveryMechanisms.add("xs");

      const torrent = await new Promise<Torrent>((resolve, reject) => {
        let settled = false;
        let trackerWarnings = 0;
        const activeRef: { current?: Torrent } = {};
        const finishReject = (error: Error) => {
          if (settled) return;
          settled = true;
          cleanup();
          reject(error);
        };

        const abort = () => {
          const peerCount = activeRef.current?.numPeers ?? 0;
          const reason = timeoutReason({
            aborted: Boolean(signal?.aborted),
            hasDhtError: Boolean(dhtError?.()),
            hasExplicitSources: Boolean(trackers.length || peers.length),
            peerCount,
            hasTrackers: trackers.length > 0,
            trackerWarnings,
          });
          this.logger.warn(
            {
              err: reason,
              infoHash: parsed.infoHash,
              peers: peerCount,
              blockedPeers,
              trackerWarnings,
              mechanisms: [...discoveryMechanisms],
              dht: dhtStats?.(),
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
          operation.removeEventListener("abort", abort);
          if (!shared) client.removeListener("error", failure);
        }

        if (!shared) client.on("error", failure);
        operation.addEventListener("abort", abort, { once: true });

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
            if (!discoveryMechanisms.size && (dhtStats?.()?.peersDiscovered ?? 0) > 0)
              discoveryMechanisms.add("dht");
            this.logger.info?.(
              {
                infoHash: parsed.infoHash,
                mechanisms: [...discoveryMechanisms],
                peerDiscoveryMs: firstPeerMs !== undefined ? Math.round(firstPeerMs) : null,
                metadataRetrievalMs,
                peers: readyTorrent.numPeers,
                blockedPeers,
                dhtNodes: dhtStats?.()?.routingTableSize ?? null,
                private: Boolean(Reflect.get(readyTorrent, "private")),
              },
              "torrent peers and metadata resolved",
            );
            resolve(readyTorrent as Torrent);
          },
        ) as Torrent;
        activeRef.current = active;
        addedTorrent = active;

        if (peers.length) discoveryMechanisms.add("manual");
        active.on("dhtAnnounce", () => {
          discoveryMechanisms.add("dht");
        });
        active.on("trackerAnnounce", () => {
          discoveryMechanisms.add("tracker");
        });
        active.on("blockedPeer", () => {
          blockedPeers++;
        });
        active.on("wire", (wire) => {
          firstPeerMs ??= performance.now() - connectStartMs;

          const utPex = Reflect.get(wire, "ut_pex") as
            { on?: (event: string, cb: () => void) => void } | undefined;
          utPex?.on?.("peer", () => {
            discoveryMechanisms.add("pex");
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
  ) {
    const connection = await this.connect(magnet, signal);
    const file = connection.torrent.files[index];
    if (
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
    );
    try {
      return await session.listen();
    } catch (error) {
      await session.close();
      throw error;
    }
  }
}
