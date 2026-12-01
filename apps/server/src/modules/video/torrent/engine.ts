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
  secureClient,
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

export class TorrentEngine {
  constructor(
    private readonly factory: ClientFactory = secureClient,
    private readonly limits: {
      cacheBytes: number;
      windowBytes: number;
      initialSeconds: number;
      aheadSeconds: number;
      stalledTimeoutMs: number;
      metadataTimeoutMs: number;
    } = TORRENT_LIMITS,
    private readonly logger: TorrentLogger = noopTorrentLogger,
  ) {}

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

  async connect(input: string, signal?: AbortSignal) {
    const parsed = await validateMagnet(input);
    const operation = AbortSignal.any([
      AbortSignal.timeout(this.limits.metadataTimeoutMs),
      ...(signal ? [signal] : []),
    ]);
    const registration = await new TorrentRegistry().create();
    let bundle: Awaited<ReturnType<ClientFactory>>;
    try {
      bundle = await this.factory(parsed.magnet, operation);
    } catch (error) {
      this.logger.warn(
        { err: error, infoHash: parsed.infoHash },
        "torrent client initialization failed",
      );
      await registration.close();
      throw error;
    }

    const { client, magnet, metadataSources = [], trackers = [], peers = [] } = bundle;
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

    try {
      const prefetched = metadataSources.length
        ? await this.prefetchMetadata(metadataSources, parsed.infoHash, trackers, peers, operation)
        : undefined;
      const torrentId = prefetched ?? magnet;

      const torrent = await new Promise<Torrent>((resolve, reject) => {
        let settled = false;
        const finishReject = (error: Error) => {
          if (settled) return;
          settled = true;
          cleanup();
          reject(error);
        };

        const abort = () => {
          const reason = signal?.aborted
            ? torrentError("Resolução de metadados cancelada", 499)
            : torrentError(
                "Tempo limite excedido ao resolver metadados do torrent (sem resposta de peers)",
                504,
              );
          this.logger.warn(
            { err: reason, infoHash: parsed.infoHash },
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
          client.removeListener("error", failure);
        }

        client.on("error", failure);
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
            resolve(readyTorrent as Torrent);
          },
        ) as Torrent;

        active.on("error", failure);
        active.on("warning", (warning) => {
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

      client.on("error", (error) => {
        this.logger.error(
          { err: error, infoHash: parsed.infoHash },
          "torrent runtime client error",
        );
      });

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

      return { client, torrent, cache, registration };
    } catch (error) {
      await destroyClient(client);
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
      await destroyClient(connection.client);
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
      await destroyClient(connection.client);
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
    );
    try {
      return await session.listen();
    } catch (error) {
      await session.close();
      throw error;
    }
  }
}
