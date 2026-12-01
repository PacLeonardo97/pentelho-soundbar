import { randomUUID } from "node:crypto";

import type { TorrentMetadataStatus, TorrentMetrics } from "@soundbot/shared";
import { z } from "zod";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { settings } from "../../../config/settings.js";
import { type PaginationHandler } from "../../../shared/pagination-handler.js";
import { runMediaTool } from "../providers/local-video-provider.js";
import { TorrentEngine } from "./engine.js";
import { noopTorrentLogger, type TorrentLogger } from "./metadata.js";
import { TorrentRegistry } from "./registry.js";
import { torrentError, validateMagnet } from "./security.js";
import { type TorrentSourceRepository, torrentVideo } from "./source-repository.js";

type Resolved = Awaited<ReturnType<TorrentEngine["metadata"]>> & {
  magnet: string;
  expires: number;
  metadataStatus: TorrentMetadataStatus;
  declaredOnly: boolean;
  notice?: string;
};
type OpenedTorrent = {
  video: ReturnType<typeof torrentVideo>;
  source: {
    path: string;
    remote: true;
    internal: true;
    hasAudio: boolean;
  };
  session: Awaited<ReturnType<TorrentEngine["open"]>>;
};

export class TorrentVideoProvider {
  private readonly resolutions = new Map<string, Resolved>();
  private resolving = false;
  private opening = false;
  private openingPromise?: Promise<void>;
  private active?: Awaited<ReturnType<TorrentEngine["open"]>>;
  private prefetching?: {
    id: string;
    abort: AbortController;
    promise: Promise<OpenedTorrent>;
  };
  private prefetched?: { id: string; result: OpenedTorrent };
  constructor(
    private readonly repository: TorrentSourceRepository,
    private readonly engine: Pick<TorrentEngine, "metadata" | "open"> &
      Partial<Pick<TorrentEngine, "initialize" | "destroy">> = new TorrentEngine(),
    private readonly logger: TorrentLogger = noopTorrentLogger,
  ) {}
  async initialize() {
    if (settings.torrentEnabled) {
      await new TorrentRegistry().cleanup();
      void this.engine.initialize?.().catch((error) => {
        this.logger.warn({ err: error }, "torrent DHT runtime warmup failed");
      });
    }
  }
  private enabled() {
    if (!settings.torrentEnabled)
      throw torrentError("Vídeos por torrent desativados nas configurações", 503);
  }
  private findCachedVerified(infoHash: string): Resolved | undefined {
    const now = Date.now();

    for (const item of this.resolutions.values()) {
      if (item.infoHash === infoHash && item.metadataStatus === "verified" && item.expires >= now) {
        return item;
      }
    }

    return undefined;
  }

  private buildStoredResolution(
    stored: NonNullable<ReturnType<TorrentSourceRepository["findByInfoHash"]>>,
    magnet: string,
  ): Omit<Resolved, "expires"> {
    return {
      infoHash: stored.info_hash,
      name: stored.title || stored.file_path || stored.info_hash,
      totalBytes: stored.file_size,
      peers: 0,
      files: [
        {
          index: stored.file_index,
          name: stored.file_path.split("/").pop() || stored.file_path,
          path: stored.file_path,
          sizeBytes: stored.file_size,
        },
      ],
      magnet,
      metadataStatus: "verified",
      declaredOnly: false,
    };
  }

  async metadata(input: string, pagination: PaginationHandler, signal?: AbortSignal) {
    this.enabled();
    if (this.resolving) throw torrentError("Já existe uma resolução de torrent em andamento", 409);
    this.resolving = true;
    try {
      const parsed = await validateMagnet(input);
      const { magnet, infoHash } = parsed;

      // 1. Check in-memory cache of recently verified metadata first (instant, no network wait).
      const cached = this.findCachedVerified(infoHash);
      let resolved: Omit<Resolved, "expires">;
      if (cached) {
        resolved = { ...cached, magnet };
      } else {
        // 2. Opportunistically try to resolve full metadata from the swarm within a bounded window.
        // Never block registration when peers are temporarily unavailable.
        const opportunisticSignal = AbortSignal.any([
          AbortSignal.timeout(TORRENT_LIMITS.opportunisticResolveTimeoutMs),
          ...(signal ? [signal] : []),
        ]);
        try {
          const data = await this.engine.metadata(magnet, opportunisticSignal);
          if (!data.files.length)
            throw torrentError("Torrent sem arquivos de vídeo compatíveis", 422);
          resolved = {
            ...data,
            magnet,
            metadataStatus: "verified",
            declaredOnly: false,
          };
        } catch (error) {
          if (signal?.aborted) throw error;

          const statusCode = (error as { statusCode?: number }).statusCode;
          // Definitive structural/metadata errors (400 / 422) must still be reported.
          if (statusCode === 400 || statusCode === 422) {
            this.logger.warn({ err: error, infoHash }, "torrent metadata validation failed");
            throw error;
          }

          // Transient network/availability condition: reuse stored SQLite metadata if known,
          // otherwise accept declared magnet fields so the user can register immediately.
          const stored = this.repository.findByInfoHash(infoHash);
          if (stored) {
            resolved = this.buildStoredResolution(stored, magnet);
          } else {
            this.logger.info?.(
              { infoHash, reason: error instanceof Error ? error.message : String(error) },
              "torrent opportunistic metadata unavailable; falling back to declared magnet fields",
            );
            resolved = {
              infoHash,
              name: parsed.name || infoHash,
              totalBytes: parsed.exactLength ?? 0,
              peers: 0,
              files: [],
              magnet,
              metadataStatus: "declared",
              declaredOnly: true,
              notice:
                "Metadados completos indisponíveis no momento. Você já pode adicionar o torrent à fila; os metadados e o arquivo de vídeo serão resolvidos automaticamente ao iniciar a reprodução.",
            };
          }
        }
      }

      for (const [id, item] of this.resolutions)
        if (item.expires < Date.now()) this.resolutions.delete(id);
      if (this.resolutions.size >= TORRENT_LIMITS.maxResolutions)
        this.resolutions.delete(this.resolutions.keys().next().value!);

      const resolutionId = randomUUID();
      this.resolutions.set(resolutionId, {
        ...resolved,
        expires: Date.now() + TORRENT_LIMITS.resolutionTtlMs,
      });

      return {
        resolutionId,
        infoHash: resolved.infoHash,
        name: resolved.name,
        totalBytes: resolved.totalBytes,
        peers: resolved.peers,
        metadataStatus: resolved.metadataStatus,
        declaredOnly: resolved.declaredOnly,
        ...(resolved.notice ? { notice: resolved.notice } : {}),
        files: pagination.response(
          resolved.files.slice(pagination.offset, pagination.offset + pagination.limit),
          resolved.files.length,
        ),
      };
    } finally {
      this.resolving = false;
    }
  }
  private resolution(id: string) {
    this.enabled();

    const item = this.resolutions.get(id);
    if (!item || item.expires < Date.now())
      throw torrentError("Resolução expirada; busque as informações novamente", 410);

    return item;
  }
  files(id: string, pagination: PaginationHandler) {
    const item = this.resolution(id);

    return pagination.response(
      item.files.slice(pagination.offset, pagination.offset + pagination.limit),
      item.files.length,
    );
  }
  item(input: { resolutionId: string; fileIndex?: number; title?: string; description?: string }) {
    const item = this.resolution(input.resolutionId);
    if (item.declaredOnly && (input.fileIndex === undefined || input.fileIndex === -1)) {
      return torrentVideo(
        this.repository.save({
          info_hash: item.infoHash,
          file_index: -1,
          magnet: item.magnet,
          file_path: "",
          file_size: item.totalBytes,
          title: input.title?.trim() || item.name || item.infoHash,
          description: input.description?.trim() || "",
        }),
      );
    }

    const file = item.files.find((entry) => entry.index === input.fileIndex);
    if (!file) throw torrentError("Selecione um arquivo de vídeo válido");

    return torrentVideo(
      this.repository.save({
        info_hash: item.infoHash,
        file_index: file.index,
        magnet: item.magnet,
        file_path: file.path,
        file_size: file.sizeBytes,
        title: input.title?.trim() || file.name,
        description: input.description?.trim() || "",
      }),
    );
  }
  get(id: string) {
    this.enabled();

    const row = this.repository.get(id);
    if (!row) throw torrentError("Referência de torrent não encontrada", 404);

    return torrentVideo(row);
  }
  private async probeAndWarm(
    row: NonNullable<ReturnType<TorrentSourceRepository["get"]>>,
    session: Awaited<ReturnType<TorrentEngine["open"]>>,
    signal: AbortSignal,
  ): Promise<OpenedTorrent> {
    signal.throwIfAborted();

    const probe = z
      .object({
        format: z.object({ duration: z.coerce.number().positive() }),
        streams: z.array(
          z.object({
            codec_type: z.string(),
            width: z.number().optional(),
            height: z.number().optional(),
            avg_frame_rate: z.string().optional(),
          }),
        ),
      })
      .parse(
        JSON.parse(
          await runMediaTool(
            "ffprobe",
            [
              "-v",
              "error",
              "-protocol_whitelist",
              "http,tcp",
              "-rw_timeout",
              String(TORRENT_LIMITS.stalledTimeoutMs * 1000),
              "-format_whitelist",
              "mov,matroska,webm,avi",
              "-probesize",
              "2097152",
              "-analyzeduration",
              "2000000",
              "-show_entries",
              "format=duration:stream=codec_type,width,height,avg_frame_rate",
              "-of",
              "json",
              session.url,
            ],
            signal,
            TORRENT_LIMITS.stalledTimeoutMs,
          ),
        ),
      );
    const video = probe.streams.find((stream) => stream.codec_type === "video");
    if (!video?.width || !video.height)
      throw torrentError("Codec ou conteúdo de vídeo incompatível", 422);

    const [numerator, denominator] = (video.avg_frame_rate ?? "0/1").split("/").map(Number);
    session.setDuration(probe.format.duration);
    await session.warm();
    signal.throwIfAborted();

    return {
      video: {
        ...torrentVideo(row),
        duration: probe.format.duration,
        width: video.width,
        height: video.height,
        fps: denominator ? numerator! / denominator : 0,
      },
      source: {
        path: session.url,
        remote: true,
        internal: true,
        hasAudio: probe.streams.some((stream) => stream.codec_type === "audio"),
      },
      session,
    };
  }
  async prefetch(id: string, signal: AbortSignal): Promise<OpenedTorrent> {
    this.enabled();
    if (this.prefetched?.id === id) return this.prefetched.result;
    if (this.prefetching?.id === id) return this.prefetching.promise;
    await this.cancelPrefetch();

    const row = this.repository.get(id);
    if (!row) throw torrentError("Referência de torrent não encontrada", 404);

    const internal = new AbortController();
    const forwardAbort = () => internal.abort(signal.reason);
    if (signal.aborted) internal.abort(signal.reason);
    else signal.addEventListener("abort", forwardAbort, { once: true });

    const promise = (async (): Promise<OpenedTorrent> => {
      let session: Awaited<ReturnType<TorrentEngine["open"]>> | undefined;
      try {
        session = await this.engine.open(
          row.magnet,
          row.file_index,
          { path: row.file_path, sizeBytes: row.file_size },
          internal.signal,
        );
        if (internal.signal.aborted) {
          await session.close();
          internal.signal.throwIfAborted();
        }

        let currentRow = row;
        if ((row.file_index < 0 || !row.file_path) && session.resolvedFile) {
          currentRow =
            this.repository.updateResolvedFile(row.id, {
              file_index: session.resolvedFile.index,
              file_path: session.resolvedFile.path,
              file_size: session.resolvedFile.sizeBytes,
              title: session.resolvedFile.name,
            }) ?? row;
        }

        const result = await this.probeAndWarm(currentRow, session, internal.signal);
        if (internal.signal.aborted) {
          await session.close();
          internal.signal.throwIfAborted();
        }

        this.prefetched = { id, result };

        return result;
      } catch (error) {
        if (session) await session.close();
        throw error;
      } finally {
        signal.removeEventListener("abort", forwardAbort);
        if (this.prefetching?.abort === internal) this.prefetching = undefined;
      }
    })();

    this.prefetching = { id, abort: internal, promise };

    return promise;
  }
  async promotePrefetched(
    id: string,
    signal: AbortSignal,
    metrics?: (value: TorrentMetrics) => void,
  ): Promise<OpenedTorrent | undefined> {
    this.enabled();
    if (this.active || this.opening) throw torrentError("Já existe uma transmissão torrent", 409);

    if (this.prefetching?.id === id) {
      const inFlight = this.prefetching;
      const forward = () => inFlight.abort.abort(signal.reason);
      if (signal.aborted) forward();
      else signal.addEventListener("abort", forward, { once: true });
      try {
        await inFlight.promise;
      } catch {
        return undefined;
      } finally {
        signal.removeEventListener("abort", forward);
      }
    }

    if (this.prefetched?.id !== id) return undefined;

    const { result } = this.prefetched;
    this.prefetched = undefined;
    if (signal.aborted) {
      await result.session.close();
      signal.throwIfAborted();
    }

    this.active = result.session;
    if (metrics) result.session.observe(metrics);
    signal.addEventListener(
      "abort",
      () => {
        void result.session.close();
      },
      { once: true },
    );

    return result;
  }
  async cancelPrefetch() {
    const inFlight = this.prefetching;
    if (inFlight) {
      inFlight.abort.abort();
      await inFlight.promise.catch(() => {});
    }

    const ready = this.prefetched;
    this.prefetched = undefined;
    await ready?.result.session.close();
  }
  async open(id: string, signal: AbortSignal, metrics?: (value: TorrentMetrics) => void) {
    this.enabled();
    if (this.active || this.opening) throw torrentError("Já existe uma transmissão torrent", 409);

    const promoted = await this.promotePrefetched(id, signal, metrics);
    if (promoted) return promoted;

    const row = this.repository.get(id);
    if (!row) throw torrentError("Referência de torrent não encontrada", 404);

    this.opening = true;

    let finishOpening!: () => void;
    this.openingPromise = new Promise<void>((resolve) => {
      finishOpening = resolve;
    });

    let currentRow = row;
    let session: Awaited<ReturnType<TorrentEngine["open"]>>;
    try {
      session = await this.engine.open(
        row.magnet,
        row.file_index,
        { path: row.file_path, sizeBytes: row.file_size },
        signal,
        metrics,
      );
      if (signal.aborted) {
        await session.close();
        signal.throwIfAborted();
      }

      if ((row.file_index < 0 || !row.file_path) && session.resolvedFile) {
        currentRow =
          this.repository.updateResolvedFile(row.id, {
            file_index: session.resolvedFile.index,
            file_path: session.resolvedFile.path,
            file_size: session.resolvedFile.sizeBytes,
            title: session.resolvedFile.name,
          }) ?? row;
      }
    } finally {
      this.opening = false;
      finishOpening();
      this.openingPromise = undefined;
    }

    this.active = session;
    if (metrics) session.observe(metrics);

    const abort = () => {
      void session.close();
    };

    signal.addEventListener("abort", abort, { once: true });
    try {
      return await this.probeAndWarm(currentRow, session, signal);
    } catch (error) {
      signal.removeEventListener("abort", abort);
      this.logger.error(
        { err: error, torrentId: id, infoHash: row.info_hash },
        "torrent open failed",
      );
      await session.close();
      if (this.active === session) this.active = undefined;
      throw error;
    }
  }
  setPaused(paused: boolean) {
    this.active?.setPaused(paused);
  }
  async close() {
    await this.openingPromise;

    const active = this.active;
    this.active = undefined;
    await active?.close();
  }
  async closeAll() {
    await Promise.all([this.close(), this.cancelPrefetch()]);
    await this.engine.destroy?.();
  }
}
