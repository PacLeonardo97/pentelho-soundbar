import type Database from "better-sqlite3";

export type SoundRequest = {
  id: string;
  soundId: number;
  commandId?: number;
  requestedBy: string;
  requestedName?: string;
  source: string;
};
export function recordSoundQueued(db: Database.Database, item: SoundRequest) {
  db.prepare(
    "INSERT OR IGNORE INTO playback_history(queue_item_id,sound_id,command_id,requested_by,requested_name,source,status,played_at) VALUES (?,?,?,?,?,?,'queued',strftime('%Y-%m-%d %H:%M:%f','now'))",
  ).run(
    item.id,
    item.soundId,
    item.commandId ?? null,
    item.requestedBy,
    item.requestedName ?? (item.source === "web" ? "admin" : item.requestedBy),
    item.source,
  );
}

export function markSoundPlaying(db: Database.Database, id: string, channelId: string | null) {
  db.prepare("UPDATE playback_history SET status='playing',channel_id=? WHERE queue_item_id=?").run(
    channelId,
    id,
  );
}

export function finishSound(
  db: Database.Database,
  id: string,
  status: "completed" | "cancelled" | "error",
  error?: string,
) {
  db.prepare("UPDATE playback_history SET status=?,error_message=? WHERE queue_item_id=?").run(
    status,
    error ?? null,
    id,
  );
}
