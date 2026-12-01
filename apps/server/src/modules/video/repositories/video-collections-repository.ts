import { randomUUID } from "node:crypto";

import type { VideoHistoryItem, VideoItem, VideoQueueItem } from "@soundbot/shared";
import type Database from "better-sqlite3";

import { finishMusic } from "../../../history.js";
import type { PaginationHandler } from "../../../shared/pagination-handler.js";
import { finishSound } from "../../history/sound-history-adapter.js";
import { type MediaQueueRecord, MediaQueueRepository } from "../../queue/media-queue-repository.js";

type HistoryRow = {
  id: string;
  video_json: string;
  played_at: string;
  status: VideoHistoryItem["status"];
  requested_by: string;
  error: string | null;
};

export type VideoRequestContext = {
  requestedBy: string;
  requestedName?: string;
  source: "web" | "teamspeak" | "api" | "event";
  commandName?: string;
};
export type QueuedVideo = VideoQueueItem & { request: VideoRequestContext };

function toQueuedVideo(record: Extract<MediaQueueRecord, { kind: "video" }>): QueuedVideo {
  return {
    id: record.id,
    video: record.payload,
    request: record.request,
  };
}

export class VideoCollectionsRepository {
  readonly mediaQueue: MediaQueueRepository;

  constructor(
    private readonly db: Database.Database,
    mediaQueue?: MediaQueueRepository,
  ) {
    this.mediaQueue = mediaQueue ?? new MediaQueueRepository(db);
  }

  add(video: VideoItem, request: VideoRequestContext, front = false) {
    const id = randomUUID();
    this.mediaQueue.add({ id, kind: "video", payload: video, request }, front);

    return { id, video };
  }

  entries(): QueuedVideo[] {
    return this.mediaQueue
      .entries()
      .filter(
        (record): record is Extract<MediaQueueRecord, { kind: "video" }> => record.kind === "video",
      )
      .map(toQueuedVideo);
  }

  take(): QueuedVideo | undefined {
    const next = this.mediaQueue.takeIf((record) => record.kind === "video");

    return next && next.kind === "video" ? toQueuedVideo(next) : undefined;
  }

  remove(id: string) {
    const removed = this.mediaQueue.remove(id);
    if (removed?.kind === "music") finishMusic(this.db, removed.id, "cancelled");
    else if (removed?.kind === "sound") finishSound(this.db, removed.id, "cancelled");

    return removed;
  }

  clear() {
    const removed = this.mediaQueue.clear();

    for (const item of removed) {
      if (item.kind === "music") finishMusic(this.db, item.id, "cancelled");
      else if (item.kind === "sound") finishSound(this.db, item.id, "cancelled");
    }

    return removed;
  }

  reorder(ids: string[]) {
    this.mediaQueue.reorder(ids);
  }

  shuffle() {
    this.mediaQueue.shuffle();
  }

  start(video: VideoItem, request: VideoRequestContext) {
    const id = randomUUID();
    this.db
      .prepare(
        "INSERT INTO video_history(id,video_json,status,requested_by,requested_name,source,command_name) VALUES (?,?,'playing',?,?,?,?)",
      )
      .run(
        id,
        JSON.stringify(video),
        request.requestedBy,
        request.requestedName ?? request.requestedBy,
        request.source,
        request.commandName ?? null,
      );

    return id;
  }

  snapshot(id: string, video: VideoItem) {
    this.db
      .prepare("UPDATE video_history SET video_json=? WHERE id=?")
      .run(JSON.stringify(video), id);
  }

  finish(id: string, status: VideoHistoryItem["status"], error?: string) {
    this.db
      .prepare(
        "UPDATE video_history SET status=?,error=? WHERE id=? AND (status NOT IN ('completed','error') OR ?='error')",
      )
      .run(status, error ?? null, id, status);
  }

  queue(pagination: PaginationHandler) {
    return this.mediaQueue.list(pagination);
  }

  private enrichVideoSourceUrl(video: VideoItem): VideoItem {
    if (video.provider !== "torrent" || video.sourceUrl) return video;

    let magnet: string | undefined;
    try {
      const row = this.db.prepare("SELECT magnet FROM torrent_sources WHERE id=?").get(video.id) as
        { magnet?: string } | undefined;
      magnet = row?.magnet;
    } catch {
      // Minimal test databases may not create torrent_sources.
    }

    const fallback = video.torrent?.infoHash
      ? `magnet:?xt=urn:btih:${video.torrent.infoHash}`
      : undefined;
    const sourceUrl = magnet ?? fallback;

    return sourceUrl ? { ...video, sourceUrl } : video;
  }

  history(pagination: PaginationHandler) {
    return this.db.transaction(() => {
      const { total } = this.db.prepare("SELECT COUNT(*) total FROM video_history").get() as {
        total: number;
      };
      const rows = this.db
        .prepare("SELECT * FROM video_history ORDER BY played_at DESC,id DESC LIMIT ? OFFSET ?")
        .all(pagination.limit, pagination.offset) as HistoryRow[];

      return pagination.response<VideoHistoryItem>(
        rows.map((row) => ({
          id: row.id,
          video: this.enrichVideoSourceUrl(JSON.parse(row.video_json) as VideoItem),
          playedAt: row.played_at,
          status: row.status,
          requestedBy: row.requested_by,
          ...(row.error ? { error: row.error } : {}),
        })),
        total,
      );
    })();
  }
}
