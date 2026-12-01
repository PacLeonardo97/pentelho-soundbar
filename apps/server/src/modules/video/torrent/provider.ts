import { randomUUID } from "node:crypto";

import type { TorrentMetrics } from "@soundbot/shared";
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
  async metadata(input: string, pagination: PaginationHandler, signal?: AbortSignal) {
    this.enabled();
    if (this.resolving) throw torrentError("Já existe uma resolução de torrent em andamento", 409);
    this.resolving = true;
    try {
      const { magnet, infoHash } = await validateMagnet(input);
      try {
        const data = await this.engine.metadata(magnet, signal);
        if (!data.files.length)
          throw torrentError("Torrent sem arquivos de vídeo compatíveis", 422);

        for (const [id, item] of this.resolutions)
          if (item.expires < Date.now()) this.resolutions.delete(id);
        if (this.resolutions.size >= TORRENT_LIMITS.maxResolutions)
          this.resolutions.delete(this.resolutions.keys().next().value!);

        const resolutionId = randomUUID();
        this.resolutions.set(resolutionId, {
          ...data,
          magnet,
          expires: Date.now() + TORRENT_LIMITS.resolutionTtlMs,
        });

        return {
          resolutionId,
          infoHash: data.infoHash,
          name: data.name,
          totalBytes: data.totalBytes,
          peers: data.peers,
          files: pagination.response(
            data.files.slice(pagination.offset, pagination.offset + pagination.limit),
            data.files.length,
          ),
        };
      } catch (error) {
        this.logger.warn({ err: error, infoHash }, "torrent metadata resolution failed");
        throw error;
      }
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
  item(input: { resolutionId: string; fileIndex: number; title?: string; description?: string }) {
    const item = this.resolution(input.resolutionId);
    const file = item.files.find((file) => file.index === input.fileIndex);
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

        const result = await this.probeAndWarm(row, session, internal.signal);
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

    let session: Awaited<ReturnType<TorrentEngine["open"]>>;
    try {
      session = await this.engine.open(
        row.magnet,
        row.file_index,
        { path: row.file_path, sizeBytes: row.file_size },
        signal,
      );
      if (signal.aborted) {
        await session.close();
        signal.throwIfAborted();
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
      return await this.probeAndWarm(row, session, signal);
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
