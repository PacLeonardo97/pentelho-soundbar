import type { VideoItem, VideoPlaybackStatus } from "@soundbot/shared";

import { videoConfig } from "../../../config/video.js";
import { PaginationHandler } from "../../../shared/pagination-handler.js";
import type {
  ClaimedVideoPrefetch,
  MediaPrefetchService,
} from "../../queue/media-prefetch-service.js";
import type { SettingsRepository } from "../../settings/repositories/settings-repository.js";
import type { YouTubeVideoProvider } from "../providers/youtube-video-provider.js";
import {
  type QueuedVideo,
  type VideoCollectionsRepository,
  type VideoRequestContext,
} from "../repositories/video-collections-repository.js";
import { publicVideo, type VideoRepository } from "../repositories/video-repository.js";
import type { TorrentVideoProvider } from "../torrent/provider.js";
import type { VideoStreamService } from "./video-stream-service.js";

export type VideoInput =
  | { provider: "local"; videoId: string }
  | { provider: "youtube"; sourceUrl: string }
  | { provider: "torrent"; videoId: string }
  | {
      provider: "torrent";
      resolutionId: string;
      fileIndex?: number;
      title?: string;
      description?: string;
    };
type Input = VideoInput;
type Stream = Pick<
  VideoStreamService,
  "canPlay" | "status" | "play" | "stop" | "pause" | "resume" | "seek" | "volume" | "syncVolume"
>;

const admin: VideoRequestContext = { requestedBy: "admin", requestedName: "admin", source: "web" };
export class VideoPlaybackService {
  private active?: QueuedVideo;
  private historyId?: string;
  private previousVideo?: QueuedVideo;
  private busy = false;
  private autoAdvanceCancelled = false;
  private generation = 0;
  private resolving?: AbortController;
  private repeatMode: "off" | "one" | "all" = "off";
  onAudioNext?: () => Promise<void> | void;
  isAudioActive?: () => boolean;
  onQueueChanged?: () => void;
  constructor(
    private readonly stream: Stream,
    private readonly catalog: VideoRepository,
    private readonly collections: VideoCollectionsRepository,
    private readonly youtube: Pick<YouTubeVideoProvider, "search">,
    private readonly settings: SettingsRepository,
    private readonly notify: (type: string, payload: unknown) => void,
    private readonly torrent?: TorrentVideoProvider,
    private readonly prefetch?: MediaPrefetchService,
  ) {
    const saved = settings.get("video_repeat");
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (parsed === "off" || parsed === "one" || parsed === "all") this.repeatMode = parsed;
    }
  }
  get status() {
    this.stream.status.repeat = this.repeatMode;

    return this.stream.status;
  }
  private changed() {
    this.onQueueChanged?.();
    this.notify("video:queue", {});
    this.notify("queue.updated", {});
  }
  async resolve(input: Input, signal?: AbortSignal) {
    if (input.provider === "torrent") {
      if (!this.torrent)
        throw Object.assign(new Error("Provider torrent indisponível"), { statusCode: 503 });

      return "videoId" in input ? this.torrent.get(input.videoId) : this.torrent.item(input);
    }

    if (input.provider === "youtube") {
      const video = (await this.youtube.search(input.sourceUrl, signal))[0];
      if (!video) throw Object.assign(new Error("Vídeo não encontrado"), { statusCode: 404 });

      return video;
    }

    if (!videoConfig.VIDEO_LOCAL_ENABLED)
      throw Object.assign(new Error("Biblioteca local desativada"), { statusCode: 503 });

    const row = this.catalog.get(input.videoId);
    if (!row) throw Object.assign(new Error("Vídeo não encontrado"), { statusCode: 404 });

    return publicVideo(row);
  }
  async playInput(input: string, request: VideoRequestContext = admin) {
    const title = input.trim();
    if (!title) throw Object.assign(new Error("Informe o nome do vídeo"), { statusCode: 400 });

    const local =
      !videoConfig.VIDEO_LOCAL_ENABLED || /^https?:/i.test(title)
        ? undefined
        : this.catalog.list(new PaginationHandler({ limit: "1" }), title).data[0];
    const video = local ?? (await this.youtube.search(title))[0];
    if (!video) throw Object.assign(new Error("Vídeo não encontrado"), { statusCode: 404 });

    return this.enqueueVideo(video, request);
  }
  async enqueue(input: Input, request: VideoRequestContext = admin) {
    return this.enqueueVideo(await this.resolve(input), request);
  }
  private async enqueueVideo(video: VideoItem, request: VideoRequestContext) {
    const queued = this.collections.add(video, request);
    this.changed();
    if (
      !this.status.currentVideo &&
      !this.busy &&
      this.stream.canPlay &&
      this.collections.mediaQueue.peek()?.id === queued.id
    )
      await this.next();

    return queued;
  }
  async play(input: Input, request: VideoRequestContext = admin) {
    if (this.busy || this.status.currentVideo)
      throw Object.assign(new Error("Já existe uma transmissão; adicione o vídeo à fila"), {
        statusCode: 409,
      });

    if (this.isAudioActive?.()) {
      if (!videoConfig.VIDEO_ENABLED)
        throw Object.assign(
          new Error(
            "Ative VIDEO_ENABLED=true e reinicie o backend para usar o cliente com suporte a screen sharing.",
          ),
          { statusCode: 503 },
        );

      await this.enqueue(input, request);

      return this.status;
    }

    this.busy = true;
    try {
      const generation = this.generation;
      this.resolving = new AbortController();

      const video = await this.resolve(input, this.resolving.signal);
      if (generation !== this.generation)
        throw Object.assign(new Error("Reprodução cancelada"), { statusCode: 409 });

      return await this.start({ id: "direct", video, request });
    } finally {
      this.busy = false;
    }
  }
  private async start(item: QueuedVideo, claimed?: ClaimedVideoPrefetch) {
    this.autoAdvanceCancelled = false;
    this.active = item;
    this.historyId = this.collections.start(item.video, item.request);
    try {
      return await this.stream.play(
        item.video.provider === "youtube" ? item.video.sourceUrl! : item.video.id,
        item.video.provider,
        claimed,
      );
    } catch (error) {
      claimed?.dispose();
      this.collections.finish(
        this.historyId,
        "error",
        error instanceof Error ? error.message : String(error),
      );
      throw error;
    }
  }
  async next(): Promise<VideoPlaybackStatus> {
    const head = this.collections.mediaQueue.peek();
    if (head && head.kind === "video" && !this.stream.canPlay)
      throw Object.assign(
        new Error("Conecte o bot e pare o áudio antes de avançar a fila de vídeo"),
        { statusCode: 409 },
      );
    if (this.busy)
      throw Object.assign(new Error("Operação de vídeo em andamento"), { statusCode: 409 });

    let handoffToAudio = false;
    this.busy = true;
    try {
      if (this.active) this.previousVideo = this.active;
      await this.stream.stop();

      const currentHead = this.collections.mediaQueue.peek();
      if (currentHead && currentHead.kind !== "video") {
        this.active = undefined;
        handoffToAudio = true;

        return this.status;
      }

      const next = this.collections.take();
      const claimed = next ? this.prefetch?.claimVideo(next.id) : undefined;
      this.changed();
      if (next) {
        try {
          return await this.start(next, claimed);
        } catch (error) {
          // A bounded queue is consumed at most once; failed items cannot stall later entries.
          if (this.collections.mediaQueue.count() > 0) {
            this.busy = false;

            return await this.next();
          }

          throw error;
        }
      }

      this.active = undefined;

      return this.status;
    } finally {
      this.busy = false;
      if (handoffToAudio) void Promise.resolve(this.onAudioNext?.()).catch(() => {});
    }
  }
  async previous() {
    if (!this.previousVideo)
      throw Object.assign(new Error("Nenhum vídeo anterior"), { statusCode: 409 });
    if (this.busy)
      throw Object.assign(new Error("Operação de vídeo em andamento"), { statusCode: 409 });
    this.busy = true;
    try {
      const previous = this.previousVideo;
      this.previousVideo = this.active;
      if (this.active) this.collections.add(this.active.video, this.active.request, true);
      await this.stream.stop();
      this.changed();

      return await this.start(previous);
    } finally {
      this.busy = false;
    }
  }
  async ended() {
    if (this.autoAdvanceCancelled) return;
    if (this.active && this.repeatMode !== "off")
      this.collections.add(this.active.video, this.active.request, this.repeatMode === "one");
    await this.next();
  }
  handleEvent(type: string, payload: unknown) {
    if (!this.historyId) return;
    if (type === "video:published" && this.stream.status.currentVideo) {
      if (this.active) this.active.video = this.stream.status.currentVideo;
      this.collections.snapshot(this.historyId, this.stream.status.currentVideo);
    }

    if (type === "video:ended") this.collections.finish(this.historyId, "completed");
    if (type === "video:stopped") this.collections.finish(this.historyId, "stopped");
    if (type === "video:error") {
      this.collections.finish(this.historyId, "error", (payload as { error?: string })?.error);
      if (!this.busy && !this.autoAdvanceCancelled && this.collections.mediaQueue.count() > 0)
        queueMicrotask(() => {
          void this.next().catch(() => {});
        });
    }
  }
  repeat(value?: "off" | "one" | "all") {
    const modes = ["off", "one", "all"] as const;
    this.repeatMode = value ?? modes[(modes.indexOf(this.repeatMode) + 1) % 3]!;
    this.settings.set("video_repeat", this.repeatMode);
    this.notify("video:state", { ...this.status, state: this.status.state.toLowerCase() });

    return this.status;
  }
  shuffle() {
    this.collections.shuffle();
    this.changed();

    return { ok: true };
  }
  reorder(ids: string[]) {
    this.collections.reorder(ids);
    this.changed();

    return { ok: true };
  }
  remove(id: string) {
    this.collections.remove(id);
    this.changed();

    return { ok: true };
  }
  clear() {
    this.collections.clear();
    this.changed();

    return { ok: true };
  }
  async stop() {
    this.generation++;
    this.resolving?.abort();
    this.autoAdvanceCancelled = true;
    this.prefetch?.clear();

    const result = await this.stream.stop();
    if (this.active) this.previousVideo = this.active;
    this.active = undefined;

    return result;
  }
  pause() {
    return this.stream.pause();
  }
  resume() {
    return this.stream.resume();
  }
  seek(position: number) {
    return this.stream.seek(position);
  }
  syncVolume(value: number) {
    this.stream.syncVolume(value);
  }
  volume(value: number) {
    return this.stream.volume(value);
  }
}
