import type Database from "better-sqlite3";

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

export { HistoryRepository } from "../../history/history-repository.js";
import { HistoryRepository } from "../../history/history-repository.js";
export function listHistory(database: Database.Database) {
  return new HistoryRepository(database).list(200, 0);
}
