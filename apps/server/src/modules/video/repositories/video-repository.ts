import type { VideoItem } from "@soundbot/shared";
import type Database from "better-sqlite3";

import type { PaginationHandler } from "../../../shared/pagination-handler.js";
export type VideoRow = {
  id: string;
  title: string;
  description: string;
  stored_filename: string;
  mime_type: string;
  duration: number;
  width: number;
  height: number;
  fps: number;
  size_bytes: number;
  created_at: string;
};
export function publicVideo(row: VideoRow): VideoItem {
  return {
    id: row.id,
    provider: "local",
    title: row.title,
    description: row.description,
    thumbnailUrl: `/api/videos/${row.id}/thumbnail`,
    duration: row.duration,
    width: row.width,
    height: row.height,
    fps: row.fps,
    sizeBytes: row.size_bytes,
    createdAt: row.created_at,
  };
}

export class VideoRepository {
  constructor(private readonly db: Database.Database) {}
  get(id: string) {
    return this.db.prepare<[string], VideoRow>("SELECT * FROM videos WHERE id=?").get(id);
  }
  list(pagination: PaginationHandler, query = "") {
    return this.db.transaction(() => {
      const filter = `%${query.replace(/[\\%_]/g, "\\$&")}%`;
      const total = this.db
        .prepare("SELECT COUNT(*) total FROM videos WHERE title LIKE ? ESCAPE '\\'")
        .get(filter) as { total: number };
      const rows = this.db
        .prepare(
          "SELECT * FROM videos WHERE title LIKE ? ESCAPE '\\' ORDER BY CASE WHEN lower(title)=lower(?) THEN 0 ELSE 1 END,created_at DESC,id ASC LIMIT ? OFFSET ?",
        )
        .all(filter, query, pagination.limit, pagination.offset) as VideoRow[];

      return pagination.response(rows.map(publicVideo), total.total);
    })();
  }
  size() {
    return (
      this.db.prepare("SELECT COALESCE(SUM(size_bytes),0) size FROM videos").get() as {
        size: number;
      }
    ).size;
  }
  add(row: Omit<VideoRow, "created_at">) {
    this.db
      .prepare(
        "INSERT INTO videos(id,title,description,stored_filename,mime_type,duration,width,height,fps,size_bytes) VALUES (@id,@title,@description,@stored_filename,@mime_type,@duration,@width,@height,@fps,@size_bytes)",
      )
      .run(row);

    return this.get(row.id)!;
  }
  update(id: string, title: string, description: string) {
    this.db
      .prepare("UPDATE videos SET title=?,description=? WHERE id=?")
      .run(title, description, id);

    return this.get(id)!;
  }
  delete(id: string) {
    this.db.prepare("DELETE FROM videos WHERE id=?").run(id);
  }
}
