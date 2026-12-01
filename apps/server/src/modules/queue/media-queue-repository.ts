import { randomInt } from "node:crypto";

import type { MediaQueueKind, UnifiedQueueItem, VideoItem } from "@soundbot/shared";
import type Database from "better-sqlite3";

import type { PaginationHandler } from "../../shared/pagination-handler.js";

export type MediaQueueRequestContext = {
  requestedBy: string;
  requestedName?: string;
  source: "teamspeak" | "web" | "api" | "event";
  commandName?: string;
  commandId?: number;
};

export type SoundQueuePayload = { soundId: number; seekMs?: number };
export type MusicQueuePayload = { musicId: number; seekMs?: number };

export type MediaQueueRecord =
  | { id: string; kind: "sound"; payload: SoundQueuePayload; request: MediaQueueRequestContext }
  | { id: string; kind: "music"; payload: MusicQueuePayload; request: MediaQueueRequestContext }
  | { id: string; kind: "video"; payload: VideoItem; request: MediaQueueRequestContext };

type QueueRow = {
  id: string;
  kind: MediaQueueKind;
  payload_json: string;
  request_json: string;
};

const MAX_UNIFIED_QUEUE_SIZE = 1000;

function parseRequest(raw: string): MediaQueueRequestContext {
  const parsed = JSON.parse(raw) as Partial<MediaQueueRequestContext>;

  return {
    requestedBy: parsed.requestedBy ?? "admin",
    source: parsed.source ?? "web",
    ...(parsed.requestedName ? { requestedName: parsed.requestedName } : {}),
    ...(parsed.commandName ? { commandName: parsed.commandName } : {}),
    ...(parsed.commandId !== undefined ? { commandId: parsed.commandId } : {}),
  };
}

function parseRow(row: QueueRow): MediaQueueRecord {
  const request = parseRequest(row.request_json);
  if (row.kind === "video")
    return {
      id: row.id,
      kind: "video",
      payload: JSON.parse(row.payload_json) as VideoItem,
      request,
    };
  if (row.kind === "music")
    return {
      id: row.id,
      kind: "music",
      payload: JSON.parse(row.payload_json) as MusicQueuePayload,
      request,
    };

  return {
    id: row.id,
    kind: "sound",
    payload: JSON.parse(row.payload_json) as SoundQueuePayload,
    request,
  };
}

export class MediaQueueRepository {
  constructor(private readonly db: Database.Database) {}

  count() {
    const { total } = this.db.prepare("SELECT COUNT(*) total FROM media_queue").get() as {
      total: number;
    };

    return total;
  }

  add(record: MediaQueueRecord, front = false, limit = MAX_UNIFIED_QUEUE_SIZE) {
    if (this.count() >= limit)
      throw Object.assign(new Error("Fila de reprodução cheia"), { statusCode: 409 });

    this.db.transaction(() => {
      if (front) this.db.prepare("UPDATE media_queue SET position=position+1").run();
      this.db
        .prepare(
          "INSERT INTO media_queue(id,kind,position,payload_json,request_json) VALUES (?,?,?,?,?)",
        )
        .run(
          record.id,
          record.kind,
          front
            ? 0
            : (
                this.db
                  .prepare("SELECT COALESCE(MAX(position),-1)+1 value FROM media_queue")
                  .get() as { value: number }
              ).value,
          JSON.stringify(record.payload),
          JSON.stringify(record.request),
        );
    })();

    return record;
  }

  entries(): MediaQueueRecord[] {
    return (
      this.db
        .prepare(
          "SELECT id,kind,payload_json,request_json FROM media_queue ORDER BY position ASC,id ASC",
        )
        .all() as QueueRow[]
    ).map(parseRow);
  }

  peek(): MediaQueueRecord | undefined {
    const row = this.db
      .prepare(
        "SELECT id,kind,payload_json,request_json FROM media_queue ORDER BY position ASC,id ASC LIMIT 1",
      )
      .get() as QueueRow | undefined;

    return row ? parseRow(row) : undefined;
  }

  get(id: string): MediaQueueRecord | undefined {
    const row = this.db
      .prepare("SELECT id,kind,payload_json,request_json FROM media_queue WHERE id=?")
      .get(id) as QueueRow | undefined;

    return row ? parseRow(row) : undefined;
  }

  take(): MediaQueueRecord | undefined {
    return this.db.transaction(() => {
      const next = this.peek();
      if (next) this.db.prepare("DELETE FROM media_queue WHERE id=?").run(next.id);

      return next;
    })();
  }

  takeIf(predicate: (record: MediaQueueRecord) => boolean): MediaQueueRecord | undefined {
    return this.db.transaction(() => {
      const next = this.peek();
      if (!next || !predicate(next)) return undefined;
      this.db.prepare("DELETE FROM media_queue WHERE id=?").run(next.id);

      return next;
    })();
  }

  remove(id: string): MediaQueueRecord | undefined {
    return this.db.transaction(() => {
      const existing = this.get(id);
      if (existing) this.db.prepare("DELETE FROM media_queue WHERE id=?").run(id);

      return existing;
    })();
  }

  clear(): MediaQueueRecord[] {
    return this.db.transaction(() => {
      const removed = this.entries();
      this.db.prepare("DELETE FROM media_queue").run();

      return removed;
    })();
  }

  replaceAll(records: MediaQueueRecord[]) {
    this.db.transaction(() => {
      this.db.prepare("DELETE FROM media_queue").run();

      const insert = this.db.prepare(
        "INSERT INTO media_queue(id,kind,position,payload_json,request_json) VALUES (?,?,?,?,?)",
      );
      records.forEach((record, index) => {
        insert.run(
          record.id,
          record.kind,
          index,
          JSON.stringify(record.payload),
          JSON.stringify(record.request),
        );
      });
    })();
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

      const update = this.db.prepare("UPDATE media_queue SET position=? WHERE id=?");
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

  private requestMeta(request: MediaQueueRequestContext) {
    return {
      requestedBy: request.requestedBy,
      ...(request.requestedName ? { requestedName: request.requestedName } : {}),
      source: request.source,
    };
  }

  private videoToUnified(record: Extract<MediaQueueRecord, { kind: "video" }>): UnifiedQueueItem {
    return {
      id: record.id,
      kind: "video",
      title: record.payload.title,
      provider: record.payload.provider,
      durationMs: record.payload.duration > 0 ? Math.round(record.payload.duration * 1000) : null,
      sizeBytes: record.payload.sizeBytes,
      ...this.requestMeta(record.request),
      soundId: 0,
      video: record.payload,
    };
  }

  private musicToUnified(record: Extract<MediaQueueRecord, { kind: "music" }>): UnifiedQueueItem {
    const track = this.db
      .prepare("SELECT title,provider,duration_ms FROM music_tracks WHERE id=?")
      .get(record.payload.musicId) as
      { title: string; provider: string; duration_ms: number | null } | undefined;
    const provider =
      track?.provider === "youtube" ||
      track?.provider === "youtube_music" ||
      track?.provider === "spotify"
        ? track.provider
        : "youtube";

    return {
      id: record.id,
      kind: "music",
      title: track?.title || "Áudio indisponível",
      provider,
      durationMs: track?.duration_ms ?? null,
      ...this.requestMeta(record.request),
      soundId: 0,
      musicId: record.payload.musicId,
    };
  }

  private soundToUnified(record: Extract<MediaQueueRecord, { kind: "sound" }>): UnifiedQueueItem {
    const sound = this.db
      .prepare("SELECT name,duration_ms,size_bytes FROM sounds WHERE id=?")
      .get(record.payload.soundId) as
      { name: string; duration_ms: number | null; size_bytes: number | null } | undefined;

    return {
      id: record.id,
      kind: "sound",
      title: sound?.name || "Áudio indisponível",
      provider: "soundboard",
      durationMs: sound?.duration_ms ?? null,
      ...(sound?.size_bytes ? { sizeBytes: sound.size_bytes } : {}),
      ...this.requestMeta(record.request),
      soundId: record.payload.soundId,
    };
  }

  toUnifiedItem(record: MediaQueueRecord): UnifiedQueueItem {
    if (record.kind === "video") return this.videoToUnified(record);
    if (record.kind === "music") return this.musicToUnified(record);

    return this.soundToUnified(record);
  }

  list(pagination: PaginationHandler) {
    return this.db.transaction(() => {
      const total = this.count();
      const rows = this.db
        .prepare(
          "SELECT id,kind,payload_json,request_json FROM media_queue ORDER BY position ASC,id ASC LIMIT ? OFFSET ?",
        )
        .all(pagination.limit, pagination.offset) as QueueRow[];

      return pagination.response<UnifiedQueueItem>(
        rows.map((row) => this.toUnifiedItem(parseRow(row))),
        total,
      );
    })();
  }

  listAll(): UnifiedQueueItem[] {
    return this.entries().map((record) => this.toUnifiedItem(record));
  }
}
