import type { TorrentMetrics, VideoItem, VideoProvider } from "@soundbot/shared";

import type { AudioPipeline } from "../audio/audio-pipeline.js";
import type { VideoMediaSource } from "../video/providers/youtube-video-provider.js";
import type { MediaQueueRecord, MediaQueueRepository } from "./media-queue-repository.js";

export type PrefetchedVideoResult = {
  video: VideoItem;
  source: VideoMediaSource;
  promote?: (
    signal: AbortSignal,
    metrics?: (value: TorrentMetrics) => void,
  ) => Promise<{ video: VideoItem; source: VideoMediaSource } | undefined>;
  dispose?: () => Promise<void> | void;
};

export type VideoPrefetchAdapter = {
  isActive: () => boolean;
  prefetch: (video: VideoItem, signal: AbortSignal) => Promise<PrefetchedVideoResult>;
};

export type ClaimedVideoPrefetch = {
  readonly itemId: string;
  readonly provider: VideoProvider;
  readonly sourceKey: string;
  consume: (
    signal: AbortSignal,
    metrics?: (value: TorrentMetrics) => void,
  ) => Promise<{ video: VideoItem; source: VideoMediaSource } | undefined>;
  dispose: () => void;
};

type PreparedAudio = {
  kind: "audio";
  itemId: string;
  mediaKind: "sound" | "music";
  pipeline: AudioPipeline;
};

type PreparedVideo = {
  kind: "video";
  itemId: string;
  provider: VideoProvider;
  sourceKey: string;
  abort: AbortController;
  promise: Promise<PrefetchedVideoResult>;
  resolved?: PrefetchedVideoResult;
  failed: boolean;
  disposed: boolean;
};

type PreparedEntry = PreparedAudio | PreparedVideo;

export function videoSourceKey(video: Pick<VideoItem, "id" | "provider" | "sourceUrl">) {
  return video.provider === "youtube" ? (video.sourceUrl ?? video.id) : video.id;
}

function abortPromise(signal: AbortSignal): Promise<never> {
  return new Promise((_resolve, reject) => {
    if (signal.aborted) {
      reject(signal.reason ?? new Error("Operação cancelada"));

      return;
    }

    signal.addEventListener(
      "abort",
      () => reject(signal.reason ?? new Error("Operação cancelada")),
      { once: true },
    );
  });
}

export class MediaPrefetchService {
  private prepared?: PreparedEntry;
  private attemptedId?: string;
  private videoAdapter?: VideoPrefetchAdapter;

  constructor(
    private readonly mediaQueue: MediaQueueRepository,
    private readonly isAudioActive: () => boolean,
    private readonly isSuspended: () => boolean,
    private readonly createAudioPipeline: (
      record: Extract<MediaQueueRecord, { kind: "sound" | "music" }>,
    ) => AudioPipeline,
    private readonly emit: (type: string, payload: unknown) => void,
  ) {}

  attachVideo(adapter?: VideoPrefetchAdapter) {
    this.videoAdapter = adapter;
  }

  get state(): { itemId: string; kind: "sound" | "music" | "video" } | null {
    if (!this.prepared) return null;
    if (this.prepared.kind === "audio")
      return { itemId: this.prepared.itemId, kind: this.prepared.mediaKind };

    return { itemId: this.prepared.itemId, kind: "video" };
  }

  private isAnyPlaying() {
    return this.isAudioActive() || Boolean(this.videoAdapter?.isActive());
  }

  private disposeEntry(entry?: PreparedEntry) {
    if (!entry) return;
    if (entry.kind === "audio") {
      entry.pipeline.close();

      return;
    }

    if (entry.disposed) return;
    entry.disposed = true;
    entry.abort.abort();

    const dispose = entry.resolved?.dispose;
    if (dispose) void Promise.resolve(dispose()).catch(() => {});
  }

  clear() {
    this.disposeEntry(this.prepared);
    this.prepared = undefined;
    this.attemptedId = undefined;
  }

  sync() {
    const head = this.mediaQueue.peek();
    if (this.prepared && this.prepared.itemId !== head?.id) {
      this.disposeEntry(this.prepared);
      this.prepared = undefined;
    }

    if (!head) {
      this.attemptedId = undefined;

      return;
    }

    if (!this.isAnyPlaying() || this.isSuspended()) {
      this.clear();

      return;
    }

    if (this.prepared || this.attemptedId === head.id) return;
    if (head.kind === "video") {
      this.startVideoPrefetch(head);

      return;
    }

    this.startAudioPrefetch(head);
  }

  private startAudioPrefetch(record: Extract<MediaQueueRecord, { kind: "sound" | "music" }>) {
    this.attemptedId = record.id;
    try {
      const pipeline = this.createAudioPipeline(record);
      this.prepared = {
        kind: "audio",
        itemId: record.id,
        mediaKind: record.kind,
        pipeline,
      };
      this.emit("playback.prebuffer.started", { id: record.id, kind: record.kind });
    } catch (error) {
      this.emit("playback.prebuffer.error", {
        id: record.id,
        kind: record.kind,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }

  private startVideoPrefetch(record: Extract<MediaQueueRecord, { kind: "video" }>) {
    if (!this.videoAdapter) return;
    this.attemptedId = record.id;

    const abort = new AbortController();
    const sourceKey = videoSourceKey(record.payload);
    const entry: PreparedVideo = {
      kind: "video",
      itemId: record.id,
      provider: record.payload.provider,
      sourceKey,
      abort,
      promise: Promise.resolve() as unknown as Promise<PrefetchedVideoResult>,
      failed: false,
      disposed: false,
    };

    entry.promise = this.videoAdapter
      .prefetch(record.payload, abort.signal)
      .then((result) => {
        if (entry.disposed || abort.signal.aborted) {
          void Promise.resolve(result.dispose?.()).catch(() => {});
          throw new Error("Pré-carregamento cancelado");
        }

        entry.resolved = result;

        return result;
      })
      .catch((error: unknown) => {
        entry.failed = true;
        if (this.prepared === entry) this.prepared = undefined;
        if (!entry.disposed && !abort.signal.aborted) {
          this.emit("playback.prebuffer.error", {
            id: record.id,
            kind: "video",
            provider: record.payload.provider,
            error: error instanceof Error ? error.message : String(error),
          });
        }

        throw error;
      });
    // Prevent unhandled rejection when prefetch fails in the background before being claimed.
    entry.promise.catch(() => {});
    this.prepared = entry;
    this.emit("playback.prebuffer.started", {
      id: record.id,
      kind: "video",
      provider: record.payload.provider,
    });
  }

  takeAudio(itemId: string): AudioPipeline | undefined {
    const prepared = this.prepared;
    if (prepared?.kind === "audio" && prepared.itemId === itemId && !prepared.pipeline.error) {
      this.prepared = undefined;
      this.attemptedId = undefined;
      this.emit("playback.prebuffer.used", {
        id: itemId,
        kind: prepared.mediaKind,
        bufferedBytes: prepared.pipeline.bufferedBytes,
      });

      return prepared.pipeline;
    }

    this.clear();

    return undefined;
  }

  private detachVideo(entry: PreparedVideo): ClaimedVideoPrefetch {
    this.prepared = undefined;
    this.attemptedId = undefined;

    let consumed = false;

    return {
      itemId: entry.itemId,
      provider: entry.provider,
      sourceKey: entry.sourceKey,
      consume: async (signal, metrics) => {
        if (consumed || entry.disposed || entry.failed) return undefined;
        consumed = true;
        try {
          const result =
            entry.resolved ?? (await Promise.race([entry.promise, abortPromise(signal)]));
          if (signal.aborted || entry.disposed) {
            this.disposeEntry(entry);

            return undefined;
          }

          if (result.promote) {
            const promoted = await result.promote(signal, metrics);
            if (!promoted) return undefined;
            this.emit("playback.prebuffer.used", {
              id: entry.itemId,
              kind: "video",
              provider: entry.provider,
            });

            return promoted;
          }

          this.emit("playback.prebuffer.used", {
            id: entry.itemId,
            kind: "video",
            provider: entry.provider,
          });

          return { video: result.video, source: result.source };
        } catch {
          return undefined;
        }
      },
      dispose: () => {
        if (!consumed) this.disposeEntry(entry);
      },
    };
  }

  claimVideo(itemId: string): ClaimedVideoPrefetch | undefined {
    const prepared = this.prepared;
    if (prepared?.kind === "video" && prepared.itemId === itemId && !prepared.failed)
      return this.detachVideo(prepared);

    return undefined;
  }

  takeVideo(sourceKey: string, provider: VideoProvider): ClaimedVideoPrefetch | undefined {
    const prepared = this.prepared;
    if (
      prepared?.kind === "video" &&
      prepared.provider === provider &&
      prepared.sourceKey === sourceKey &&
      !prepared.failed
    )
      return this.detachVideo(prepared);

    return undefined;
  }
}
