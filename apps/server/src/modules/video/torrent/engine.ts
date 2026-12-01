import parseTorrent from "parse-torrent";
import type { StoreOptions, TorrentOptions } from "webtorrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { BoundedChunkStore } from "./chunk-store.js";
import { guardMetadata, validateTorrentMetadata } from "./metadata.js";
import { TorrentRegistry } from "./registry.js";
import {
  type ClientFactory,
  destroyClient,
  invalidatePiece,
  limitMetadata,
  secureClient,
  type Torrent,
} from "./sdk.js";
import { fetchSafeMetadata, safeVideoFile, torrentError, validateMagnet } from "./security.js";
import { TorrentSession } from "./session.js";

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
  ) {}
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
      await registration.close();
      throw error;
    }

    const { client, magnet, metadataSources = [] } = bundle;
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
      const torrent = await new Promise<Torrent>((resolve, reject) => {
        const xsController = new AbortController();
        const abort = () => {
          cleanup();
          reject(torrentError("Resolução de metadados cancelada ou expirou", 504));
        };

        const failure = () => {
          cleanup();
          reject(torrentError("Não foi possível conectar ao torrent", 502));
        };

        function cleanup() {
          xsController.abort();
          operation.removeEventListener("abort", abort);
          client.removeListener("error", failure);
        }

        client.on("error", failure);
        operation.addEventListener("abort", abort, { once: true });

        const active = client.add(
          magnet,
          {
            store: SessionStore as unknown as NonNullable<TorrentOptions["store"]>,
            storeCacheSlots: 0,
            deselect: true,
            destroyStoreOnDestroy: true,
          },
          (torrent) => {
            cleanup();
            resolve(torrent as Torrent);
          },
        ) as Torrent;
        guardMetadata(active, this.limits.cacheBytes, () => {
          cleanup();
          reject(torrentError("Metadados inseguros ou incompatíveis", 422));
        });
        limitMetadata(active);

        if (metadataSources.length) {
          const xsSignal = AbortSignal.any([operation, xsController.signal]);
          void (async () => {
            for (const source of metadataSources) {
              if (xsSignal.aborted || active.destroyed || active.metadata) return;
              try {
                const buffer = await fetchSafeMetadata(source.url, { signal: xsSignal });
                const validated = validateTorrentMetadata(
                  await parseTorrent(buffer),
                  parsed.infoHash,
                  this.limits.cacheBytes,
                );
                if (xsSignal.aborted || active.destroyed || active.metadata) return;

                const onMetadata = Reflect.get(active, "_onMetadata") as
                  ((value: unknown) => Promise<void>) | undefined;
                if (onMetadata) await onMetadata.call(active, validated);
                if (active.metadata) return;
              } catch {
                /* Discard unsafe/unavailable xs source and fall back to remaining mechanisms. */
              }
            }
          })();
        }

        if (operation.aborted) abort();
      });
      client.on("error", () => {});
      if (
        torrent.infoHash !== parsed.infoHash ||
        !cache ||
        !torrent.metadata ||
        torrent.metadata.byteLength > TORRENT_LIMITS.metadataBytes ||
        torrent.files.length > TORRENT_LIMITS.maxFiles ||
        torrent.pieces.length > TORRENT_LIMITS.maxPieces ||
        torrent.pieceLength > Math.min(this.limits.cacheBytes, TORRENT_LIMITS.maxPieceBytes)
      )
        throw torrentError("Metadados do torrent excedem os limites permitidos");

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
