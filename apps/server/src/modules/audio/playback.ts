import { randomUUID } from "node:crypto";
import { join } from "node:path";

import OpusScript from "opusscript";

import { AudioFrameClock } from "../../audio-clock.js";
import { env } from "../../config/environment.js";
import { finishMusic, markMusicPlaying, recordMusicQueued } from "../../history.js";
import { db } from "../../infrastructure/database/connection.js";
import { applyPcmVolume } from "../../pcm-volume.js";
import { ts } from "../teamspeak/teamspeak.js";
import { AudioPipeline } from "./audio-pipeline.js";
export type QueueItem = {
  id: string;
  soundId: number;
  musicId?: number;
  seekMs?: number;
  requestedBy: string;
  requestedName?: string;
  commandName?: string;
  source: "teamspeak" | "web" | "api" | "event";
  commandId?: number;
};

const savedMusicVolume = db.prepare("SELECT value FROM settings WHERE key='music_volume'").get() as
  { value: string } | undefined;
const savedQueue = db.prepare("SELECT value FROM settings WHERE key='music_queue'").get() as
  { value: string } | undefined;
let restoredQueue: QueueItem[] = [];
if (savedQueue)
  try {
    const parsed: unknown = JSON.parse(savedQueue.value);
    if (Array.isArray(parsed))
      restoredQueue = parsed.filter((item): item is QueueItem =>
        Boolean(
          item &&
          typeof item === "object" &&
          typeof item.id === "string" &&
          typeof item.soundId === "number" &&
          typeof item.requestedBy === "string" &&
          typeof item.source === "string",
        ),
      );
  } catch {
    /* Invalid persisted queue falls back to an empty queue. */
  }

const queuedIds = new Set(restoredQueue.map((item) => item.id));

for (const row of db
  .prepare("SELECT id,queue_item_id FROM music_history WHERE status='queued'")
  .all() as Array<{ id: number; queue_item_id: string | null }>)
  if (!row.queue_item_id || !queuedIds.has(row.queue_item_id))
    db.prepare(
      "UPDATE music_history SET status='interrupted',error_message='Fila não restaurada após reinicialização' WHERE id=?",
    ).run(row.id);

const defaultMusicVolume = Number(process.env.MUSIC_DEFAULT_VOLUME ?? 20);
export class Playback {
  mediaLock = false;
  queue: QueueItem[] = restoredQueue;
  current: QueueItem | null = null;
  queueSuspended = restoredQueue.length > 0;
  volume = Number(process.env.DEFAULT_VOLUME || 50);
  musicVolume = Math.max(
    0,
    Math.min(100, Number(savedMusicVolume?.value ?? defaultMusicVolume) || 0),
  );
  progress = 0;
  paused = false;
  repeat: "off" | "one" | "all" = "off";
  previousItem: QueueItem | null = null;
  private restartItem: QueueItem | null = null;
  private active?: AudioPipeline;
  private prepared?: { itemId: string; pipeline: AudioPipeline };
  private attemptedPrefetch?: string;
  private stopped = false;
  private resumeWaiters: Array<() => void> = [];
  onChange?: (type: string, payload: unknown) => void;
  enqueue(item: QueueItem) {
    if (this.mediaLock)
      throw Object.assign(new Error("Pare o vídeo antes de reproduzir música ou efeito sonoro"), {
        statusCode: 409,
      });
    if (
      item.musicId &&
      this.queue.length >= Math.max(1, Number(process.env.MUSIC_MAX_QUEUE_SIZE || 200))
    )
      throw new Error("Fila de músicas cheia");
    if (item.musicId) recordMusicQueued(db, item);
    this.queueSuspended = !ts.status.connected;
    this.queue.push(item);
    this.onChange?.("playback.queue.updated", this.queue);
    if (this.current) this.prefetchNext();
    void this.next();

    return item;
  }
  private clearPrefetch() {
    this.prepared?.pipeline.close();
    this.prepared = undefined;
    this.attemptedPrefetch = undefined;
  }
  private createPipeline(item: QueueItem) {
    if (item.musicId) {
      const track = db
        .prepare("SELECT url,playable FROM music_tracks WHERE id=?")
        .get(item.musicId) as { url: string; playable: number } | undefined;
      if (!track) throw new Error("Áudio não encontrado");
      if (!track.playable) throw new Error("Esta fonte fornece apenas metadados");

      return new AudioPipeline({ url: track.url, seekMs: item.seekMs });
    }

    const sound = db.prepare("SELECT file_path,volume FROM sounds WHERE id=?").get(item.soundId) as
      { file_path: string; volume: number } | undefined;
    if (!sound) throw new Error("Áudio não encontrado");

    return new AudioPipeline({
      path: join(env.sounds, sound.file_path),
      seekMs: item.seekMs,
      volume: Math.min(1, Math.max(0, ((this.volume / 100) * sound.volume) / 100)),
    });
  }
  syncPrefetch() {
    const item = this.queue[0];
    if (this.prepared && this.prepared.itemId !== item?.id) this.clearPrefetch();
    if (
      !this.current ||
      this.stopped ||
      this.queueSuspended ||
      !item?.musicId ||
      this.prepared ||
      this.attemptedPrefetch === item.id
    )
      return;
    this.attemptedPrefetch = item.id;
    try {
      this.prepared = { itemId: item.id, pipeline: this.createPipeline(item) };
      this.onChange?.("playback.prebuffer.started", { id: item.id });
    } catch (error) {
      this.onChange?.("playback.prebuffer.error", {
        id: item.id,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }
  private prefetchNext() {
    this.syncPrefetch();
  }
  private takePipeline(item: QueueItem) {
    const prepared = this.prepared;
    if (prepared?.itemId === item.id && !prepared.pipeline.error) {
      this.prepared = undefined;
      this.attemptedPrefetch = undefined;
      this.onChange?.("playback.prebuffer.used", {
        id: item.id,
        bufferedBytes: prepared.pipeline.bufferedBytes,
      });

      return prepared.pipeline;
    }

    this.clearPrefetch();

    return this.createPipeline(item);
  }
  private async next() {
    if (this.mediaLock || this.queueSuspended || this.current || !this.queue.length) return;

    const item = this.queue.shift()!;
    this.current = item;
    this.stopped = false;
    this.paused = false;
    this.progress = item.seekMs || 0;

    let completed = false;
    if (item.musicId) {
      recordMusicQueued(db, item);
      markMusicPlaying(db, item.id);
    }

    this.onChange?.("playback.queue.updated", this.queue);
    this.onChange?.("playback.started", item);
    try {
      if (!ts.status.connected) throw new Error("Bot desconectado");
      this.active = this.takePipeline(item);

      const frames = await this.transmit(item, this.active);
      if (this.stopped) throw new Error("Interrompido");
      if (!frames) throw new Error("Nenhum áudio foi recebido");
      await this.active.validate();
      ts.send(new Uint8Array(0));
      this.recordCompletion(item);
      completed = true;
      this.previousItem = { ...item, seekMs: 0 };
      this.onChange?.("playback.finished", item);
    } catch (error) {
      this.recordFailure(item, error);
    } finally {
      this.finishItem(item, completed);
    }
  }
  private async waitUntilPlaying(clock: AudioFrameClock) {
    if (this.paused) {
      await new Promise<void>((resolve) => this.resumeWaiters.push(resolve));
      clock.reset();
    }

    await clock.wait();

    return !this.stopped && !this.paused;
  }
  private async transmit(item: QueueItem, pipeline: AudioPipeline) {
    const encoder = new OpusScript(48000, 2, OpusScript.Application.AUDIO);
    if (ts.streamClient) {
      // HoneyBBQ enforces the 484-byte voice-frame limit; 128kbps CBR is 320 bytes/20ms.
      encoder.encoderCTL(4002, 128000);
      encoder.encoderCTL(4006, 0);
    }

    const clock = new AudioFrameClock();
    let buffer = Buffer.alloc(0);
    let frames = 0;
    const table = item.musicId ? "music_tracks" : "sounds";
    const row = db
      .prepare(`SELECT duration_ms FROM ${table} WHERE id=?`)
      .get(item.musicId ?? item.soundId) as { duration_ms: number | null } | undefined;
    const duration = row?.duration_ms ?? Infinity;
    try {
      for await (const chunk of pipeline.pcm) {
        buffer = Buffer.concat([buffer, chunk as Buffer]);

        while (buffer.length >= 3840 && !this.stopped) {
          if (!(await this.waitUntilPlaying(clock))) {
            if (this.stopped) break;
            continue;
          }

          const pcm = buffer.subarray(0, 3840);
          buffer = buffer.subarray(3840);
          ts.send(encoder.encode(item.musicId ? applyPcmVolume(pcm, this.musicVolume) : pcm, 960));
          frames++;
          this.progress = Math.min(duration, (item.seekMs || 0) + frames * 20);
          if (frames % 10 === 0)
            this.onChange?.("playback.progress", { id: item.id, progressMs: this.progress });
          this.syncPrefetch();
        }
      }

      return frames;
    } finally {
      encoder.delete();
    }
  }
  private recordCompletion(item: QueueItem) {
    if (item.musicId) finishMusic(db, item.id, "completed");
    else
      db.prepare(
        "INSERT INTO playback_history(sound_id,command_id,requested_by,source,channel_id,status) VALUES (?,?,?,?,?,?)",
      ).run(
        item.soundId,
        item.commandId || null,
        item.requestedBy,
        item.source,
        ts.status.channelId,
        "completed",
      );
  }
  private recordFailure(item: QueueItem, error: unknown) {
    if (this.restartItem) return;

    const message = error instanceof Error ? error.message : String(error);
    const interrupted = this.stopped || message === "Interrompido";
    if (item.musicId)
      finishMusic(
        db,
        item.id,
        interrupted ? "cancelled" : "error",
        interrupted ? undefined : message,
      );
    else
      db.prepare(
        "INSERT INTO playback_history(sound_id,command_id,requested_by,source,channel_id,status,error_message) VALUES (?,?,?,?,?,?,?)",
      ).run(
        item.soundId,
        item.commandId || null,
        item.requestedBy,
        item.source,
        ts.status.channelId,
        "error",
        message,
      );
    if (!interrupted) this.onChange?.("playback.error", { item, error: message });
  }
  private finishItem(item: QueueItem, completed: boolean) {
    this.active?.close();
    this.active = undefined;
    this.current = null;
    this.progress = 0;
    this.paused = false;
    if (this.restartItem) {
      this.queue.unshift(this.restartItem);
      this.restartItem = null;
    } else if (completed && this.repeat !== "off") {
      const again = { ...item, id: randomUUID(), seekMs: 0 };
      if (this.repeat === "one") this.queue.unshift(again);
      else this.queue.push(again);
    }

    if (!this.queue.length) this.clearPrefetch();
    this.onChange?.("playback.queue.updated", this.queue);
    void this.next();
  }
  stop() {
    this.clearPrefetch();
    this.stopped = true;
    this.resume();
    this.active?.close();
    if (ts.status.connected) ts.send(new Uint8Array(0));
    this.onChange?.("playback.stopped", this.current);
  }
  suspendForIdle() {
    this.queueSuspended = true;
    this.stop();
  }
  resumeAfterIdle(resumePlayback: boolean) {
    this.queueSuspended = !resumePlayback;
    if (resumePlayback) void this.next();
  }
  skip() {
    this.stop();
  }
  pause() {
    if (!this.current || this.paused) return;
    this.paused = true;
    this.active?.pause();
    this.onChange?.("playback.paused", this.current);
  }
  resume() {
    if (!this.paused) return;
    this.paused = false;
    this.active?.resume();

    for (const resolve of this.resumeWaiters.splice(0)) resolve();
    this.onChange?.("playback.resumed", this.current);
  }
  shuffle() {
    for (let i = this.queue.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [this.queue[i], this.queue[j]] = [this.queue[j], this.queue[i]];
    }

    this.syncPrefetch();
    this.onChange?.("playback.queue.updated", this.queue);
  }
  seek(ms: number) {
    if (!this.current || !Number.isFinite(ms) || ms < 0) throw new Error("Posição inválida");
    this.restartItem = { ...this.current, seekMs: Math.floor(ms) };
    this.stop();
  }
  previous() {
    if (!this.previousItem) throw new Error("Nenhum áudio anterior");
    this.queue.unshift({ ...this.previousItem, id: randomUUID(), seekMs: 0 });
    if (this.current) this.stop();
    else void this.next();
  }
  cycleRepeat() {
    this.repeat = this.repeat === "off" ? "one" : this.repeat === "one" ? "all" : "off";
    this.onChange?.("playback.repeat.changed", this.repeat);

    return this.repeat;
  }
  setVolume(value: number) {
    this.volume = Math.max(0, Math.min(100, value));
    this.onChange?.("playback.volume.changed", this.volume);
  }
  setMusicVolume(value: number) {
    if (!Number.isInteger(value) || value < 0 || value > 100)
      throw new Error("Volume da música deve estar entre 0 e 100");
    this.musicVolume = value;
    db.prepare(
      "INSERT INTO settings(key,value) VALUES ('music_volume',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=CURRENT_TIMESTAMP",
    ).run(String(value));
    this.onChange?.("playback.music_volume.changed", value);
  }
}
export const playback = new Playback();
