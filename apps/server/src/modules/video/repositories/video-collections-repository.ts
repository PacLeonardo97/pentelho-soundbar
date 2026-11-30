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
export class VideoCollectionsRepository {
  constructor(private readonly db: Database.Database) {}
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
