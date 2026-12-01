import { randomInt, randomUUID } from "node:crypto";

import type { VideoHistoryItem, VideoItem, VideoQueueItem } from "@soundbot/shared";
import type Database from "better-sqlite3";

import type { PaginationHandler } from "../../../shared/pagination-handler.js";
type QueueRow = { id: string; video_json: string };
type HistoryRow = QueueRow & {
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
export class VideoCollectionsRepository {
  constructor(private readonly db: Database.Database) {}
  add(video: VideoItem, request: VideoRequestContext, front = false) {
    const { total } = this.db.prepare("SELECT COUNT(*) total FROM video_queue").get() as {
      total: number;
    };
    if (total >= 1000) throw Object.assign(new Error("Fila de vídeos cheia"), { statusCode: 409 });

    const id = randomUUID();
    this.db.transaction(() => {
      if (front) this.db.prepare("UPDATE video_queue SET position=position+1").run();
      this.db
        .prepare("INSERT INTO video_queue(id,video_json,position,request_json) VALUES (?,?,?,?)")
        .run(
          id,
          JSON.stringify(video),
          front
            ? 0
            : (
                this.db
                  .prepare("SELECT COALESCE(MAX(position),-1)+1 value FROM video_queue")
                  .get() as { value: number }
              ).value,
          JSON.stringify(request),
        );
    })();

    return { id, video };
  }
  entries() {
    return (
      this.db
        .prepare("SELECT id,video_json,request_json FROM video_queue ORDER BY position,id")
        .all() as Array<QueueRow & { request_json: string }>
    ).map((row) => ({
      id: row.id,
      video: JSON.parse(row.video_json) as VideoItem,
      request: {
        requestedBy: "admin",
        source: "web",
        ...JSON.parse(row.request_json),
      } as VideoRequestContext,
    }));
  }
  take() {
    return this.db.transaction(() => {
      const next = this.entries()[0];
      if (next) this.db.prepare("DELETE FROM video_queue WHERE id=?").run(next.id);

      return next;
    })();
  }
  remove(id: string) {
    this.db.prepare("DELETE FROM video_queue WHERE id=?").run(id);
  }
  clear() {
    this.db.prepare("DELETE FROM video_queue").run();
  }
  reorder(ids: string[]) {
    this.db.transaction(() => {
      const current = this.entries().map((item) => item.id);
      if (
        ids.length !== current.length ||
        new Set(ids).size !== ids.length ||
        ids.some((id) => !current.includes(id))
      )
        throw Object.assign(new Error("A fila mudou; atualize antes de reordenar"), {
          statusCode: 409,
        });

      const update = this.db.prepare("UPDATE video_queue SET position=? WHERE id=?");
      ids.forEach((id, index) => update.run(index, id));
    })();
  }
  shuffle() {
    const ids = this.entries().map((item) => item.id);

    for (let i = ids.length - 1; i > 0; i--) {
      const j = randomInt(i + 1);
      [ids[i], ids[j]] = [ids[j]!, ids[i]!];
    }

    this.reorder(ids);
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
    return this.db.transaction(() => {
      const { total } = this.db.prepare("SELECT COUNT(*) total FROM video_queue").get() as {
        total: number;
      };
      const rows = this.db
        .prepare(
          "SELECT id,video_json FROM video_queue ORDER BY position ASC,id ASC LIMIT ? OFFSET ?",
        )
        .all(pagination.limit, pagination.offset) as QueueRow[];

      return pagination.response<VideoQueueItem>(
        rows.map((row) => ({ id: row.id, video: JSON.parse(row.video_json) as VideoItem })),
        total,
      );
    })();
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
          video: JSON.parse(row.video_json) as VideoItem,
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
