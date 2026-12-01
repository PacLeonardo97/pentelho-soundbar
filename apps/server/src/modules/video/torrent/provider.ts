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
export class TorrentVideoProvider {
  private readonly resolutions = new Map<string, Resolved>();
  private resolving = false;
  private opening = false;
  private openingPromise?: Promise<void>;
  private active?: Awaited<ReturnType<TorrentEngine["open"]>>;
  constructor(
    private readonly repository: TorrentSourceRepository,
    private readonly engine: Pick<TorrentEngine, "metadata" | "open"> = new TorrentEngine(),
    private readonly logger: TorrentLogger = noopTorrentLogger,
  ) {}
  async initialize() {
    if (settings.torrentEnabled) await new TorrentRegistry().cleanup();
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
  async open(id: string, signal: AbortSignal, metrics?: (value: TorrentMetrics) => void) {
    this.enabled();
    if (this.active || this.opening) throw torrentError("Já existe uma transmissão torrent", 409);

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
}
