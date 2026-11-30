import type Database from "better-sqlite3";

import type { PaginationHandler } from "../../../shared/pagination-handler.js";

type MusicRequest = {
  id: string;
  musicId?: number;
  requestedBy: string;
  requestedName?: string;
  commandName?: string;
  source: "teamspeak" | "web" | "api" | "event";
};

export function recordMusicQueued(database: Database.Database, item: MusicRequest) {
  if (!item.musicId) return;
  database
    .prepare(
      `
    INSERT OR IGNORE INTO music_history
      (queue_item_id, track_id, requested_by, requested_name, source, command_name, status, played_at)
    VALUES (?, ?, ?, ?, ?, ?, 'queued', strftime('%Y-%m-%d %H:%M:%f','now'))
  `,
    )
    .run(
      item.id,
      item.musicId,
      item.requestedBy,
      item.requestedName ?? null,
      item.source,
      item.commandName ?? null,
    );
}

export function markMusicPlaying(database: Database.Database, queueItemId: string) {
  database
    .prepare("UPDATE music_history SET status='playing' WHERE queue_item_id=? AND status='queued'")
    .run(queueItemId);
}

export function finishMusic(
  database: Database.Database,
  queueItemId: string,
  status: "completed" | "error" | "cancelled",
  error?: string,
) {
  database
    .prepare("UPDATE music_history SET status=?, error_message=? WHERE queue_item_id=?")
    .run(status, error ?? null, queueItemId);
}

const HISTORY_QUERY = `
    SELECT kind,id,sound_id,track_id,title,sound_name,artist,requested_by,requested_name,
           source,status,error_message,played_at,command_name
    FROM (
      SELECT 'sound' AS kind,h.id,h.sound_id,NULL AS track_id,
             COALESCE(s.name,'Som removido') AS title,s.name AS sound_name,NULL AS artist,
             h.requested_by,h.requested_by AS requested_name,h.source,h.status,h.error_message,
             h.played_at,c.trigger AS command_name
      FROM playback_history h
      LEFT JOIN sounds s ON s.id=h.sound_id
      LEFT JOIN commands c ON c.id=h.command_id
      UNION ALL
      SELECT 'music' AS kind,h.id,NULL AS sound_id,h.track_id,
             COALESCE(t.title,'Música removida') AS title,NULL AS sound_name,t.artist,
             h.requested_by,COALESCE(h.requested_name,h.requested_by) AS requested_name,
             h.source,h.status,h.error_message,h.played_at,h.command_name
      FROM music_history h
      LEFT JOIN music_tracks t ON t.id=h.track_id
    )
    ORDER BY played_at DESC,id DESC,kind ASC
    LIMIT ? OFFSET ?
  `;
export function listHistory(database: Database.Database) {
  return database.prepare(HISTORY_QUERY).all(200, 0);
}

export class HistoryRepository {
  constructor(private readonly database: Database.Database) {}
  paginate(pagination: PaginationHandler) {
    return this.database.transaction(() => {
      const total = this.database
        .prepare(
          "SELECT (SELECT COUNT(*) FROM playback_history) + (SELECT COUNT(*) FROM music_history) AS total",
        )
        .get() as { total: number };
      const rows = this.database.prepare(HISTORY_QUERY).all(pagination.limit, pagination.offset);

      return pagination.response(rows, total.total);
    })();
  }
}
