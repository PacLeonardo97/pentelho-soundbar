import type { ActivityHistoryEntry } from "@soundbot/shared";
import type Database from "better-sqlite3";

import type { PaginationHandler } from "../../shared/pagination-handler.js";

export type HistoryRecord = {
  category: string;
  reference?: string;
  title: string;
  requestedBy: string;
  requestedName?: string;
  source: string;
  status: string;
  error?: string;
  metadata?: Record<string, unknown>;
};
type Row = {
  id: number;
  category: string;
  legacy_id: number | null;
  title: string;
  requested_by: string;
  requested_name: string | null;
  source: string;
  status: string;
  error_message: string | null;
  played_at: string;
  metadata_json: string;
};
/** Generic activity ledger: domain adapters provide a public snapshot, never storage paths. */
export class HistoryRepository {
  constructor(private readonly db: Database.Database) {}
  record(input: HistoryRecord) {
    const result = this.db
      .prepare(
        "INSERT INTO history_entries(category,reference,title,requested_by,requested_name,source,status,error_message,metadata_json) VALUES (?,?,?,?,?,?,?,?,?)",
      )
      .run(
        input.category,
        input.reference ?? null,
        input.title,
        input.requestedBy,
        input.requestedName ?? null,
        input.source,
        input.status,
        input.error ?? null,
        JSON.stringify(input.metadata ?? {}),
      );

    return Number(result.lastInsertRowid);
  }
  update(id: number, status: string, error?: string) {
    this.db
      .prepare("UPDATE history_entries SET status=?,error_message=? WHERE id=?")
      .run(status, error ?? null, id);
  }
  private enrichMetadata(category: string, metadata: Record<string, unknown>) {
    if (category === "video" && metadata.video && typeof metadata.video === "object") {
      const video = metadata.video as {
        id?: string;
        provider?: string;
        sourceUrl?: string;
        torrent?: { infoHash?: string };
      };
      if (video.provider === "torrent" && !video.sourceUrl) {
        let magnet: string | undefined;
        if (video.id) {
          try {
            const found = this.db
              .prepare("SELECT magnet FROM torrent_sources WHERE id=?")
              .get(video.id) as { magnet?: string } | undefined;
            magnet = found?.magnet;
          } catch {
            // Minimal test databases may not create torrent_sources.
          }
        }

        const sourceUrl =
          magnet ??
          (video.torrent?.infoHash ? `magnet:?xt=urn:btih:${video.torrent.infoHash}` : undefined);
        if (sourceUrl) return { ...metadata, video: { ...video, sourceUrl } };
      }
    }

    if (category === "music" && typeof metadata.track_id === "number" && !metadata.source_url) {
      try {
        const track = this.db
          .prepare("SELECT url FROM music_tracks WHERE id=?")
          .get(metadata.track_id) as { url?: string } | undefined;
        if (track?.url) return { ...metadata, source_url: track.url };
      } catch {
        // Minimal test databases may not create music_tracks.
      }
    }

    return metadata;
  }
  list(limit: number, offset: number, kind?: string): ActivityHistoryEntry[] {
    const rows = this.db
      .prepare(
        "SELECT * FROM history_entries WHERE (? IS NULL OR category=?) ORDER BY played_at DESC,COALESCE(legacy_id,id) DESC,category ASC,id DESC LIMIT ? OFFSET ?",
      )
      .all(kind ?? null, kind ?? null, limit, offset) as Row[];

    return rows.map((row) => {
      const metadata = this.enrichMetadata(
        row.category,
        JSON.parse(row.metadata_json) as Record<string, unknown>,
      );

      return {
        sound_id: null,
        track_id: null,
        sound_name: null,
        ...metadata,
        entry_id: row.id,
        id: row.legacy_id ?? row.id,
        kind: row.category,
        title: row.title,
        requested_by: row.requested_by,
        requested_name: row.requested_name,
        source: row.source,
        status: row.status,
        error_message: row.error_message,
        played_at: row.played_at,
        metadata,
        artist: typeof metadata.artist === "string" ? metadata.artist : null,
        command_name: typeof metadata.command_name === "string" ? metadata.command_name : null,
      };
    });
  }
  paginate(pagination: PaginationHandler, kind?: string) {
    return this.db.transaction(() => {
      const { total } = this.db
        .prepare("SELECT COUNT(*) total FROM history_entries WHERE (? IS NULL OR category=?)")
        .get(kind ?? null, kind ?? null) as { total: number };

      return pagination.response(this.list(pagination.limit, pagination.offset, kind), total);
    })();
  }
}
