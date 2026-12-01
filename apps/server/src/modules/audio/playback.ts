import { randomUUID } from "node:crypto";
import { join } from "node:path";

import OpusScript from "opusscript";

import { AudioFrameClock } from "../../audio-clock.js";
import { MUSIC_MAX_QUEUE_SIZE } from "../../config/constants/music.constants.js";
import { env } from "../../config/environment.js";
import { settings } from "../../config/settings.js";
import { finishMusic, markMusicPlaying, recordMusicQueued } from "../../history.js";
import { db, settingsService } from "../../infrastructure/database/connection.js";
import { applyPcmVolume } from "../../pcm-volume.js";
import {
  finishSound,
  markSoundPlaying,
  recordSoundQueued,
} from "../history/sound-history-adapter.js";
import { type MediaQueueRecord, MediaQueueRepository } from "../queue/media-queue-repository.js";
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

export function toQueueRecord(item: QueueItem): MediaQueueRecord {
  const request = {
    requestedBy: item.requestedBy,
    source: item.source,
    ...(item.requestedName ? { requestedName: item.requestedName } : {}),
    ...(item.commandName ? { commandName: item.commandName } : {}),
    ...(item.commandId !== undefined ? { commandId: item.commandId } : {}),
  };
  if (item.musicId)
    return {
      id: item.id,
      kind: "music",
      payload: {
        musicId: item.musicId,
        ...(item.seekMs !== undefined ? { seekMs: item.seekMs } : {}),
      },
      request,
    };

  return {
    id: item.id,
    kind: "sound",
    payload: {
      soundId: item.soundId,
      ...(item.seekMs !== undefined ? { seekMs: item.seekMs } : {}),
    },
    request,
  };
}

export function toQueueItem(
  record: Extract<MediaQueueRecord, { kind: "sound" | "music" }>,
): QueueItem {
  return {
    id: record.id,
    soundId: record.kind === "sound" ? record.payload.soundId : 0,
    ...(record.kind === "music" ? { musicId: record.payload.musicId } : {}),
    ...(record.payload.seekMs !== undefined ? { seekMs: record.payload.seekMs } : {}),
    requestedBy: record.request.requestedBy,
    ...(record.request.requestedName ? { requestedName: record.request.requestedName } : {}),
    ...(record.request.commandName ? { commandName: record.request.commandName } : {}),
    ...(record.request.commandId !== undefined ? { commandId: record.request.commandId } : {}),
    source: record.request.source,
  };
}

const sharedMediaQueue = new MediaQueueRepository(db);
const queuedIds = new Set(sharedMediaQueue.entries().map((item) => item.id));

for (const row of db
  .prepare("SELECT id,queue_item_id FROM music_history WHERE status='queued'")
  .all() as Array<{ id: number; queue_item_id: string | null }>)
  if (!row.queue_item_id || !queuedIds.has(row.queue_item_id))
    db.prepare(
      "UPDATE music_history SET status='interrupted',error_message='Fila não restaurada após reinicialização' WHERE id=?",
    ).run(row.id);

for (const row of db
  .prepare("SELECT id,queue_item_id FROM playback_history WHERE status='queued'")
  .all() as Array<{ id: number; queue_item_id: string | null }>)
  if (!row.queue_item_id || !queuedIds.has(row.queue_item_id))
    db.prepare(
      "UPDATE playback_history SET status='interrupted',error_message='Fila não restaurada após reinicialização' WHERE id=?",
    ).run(row.id);

export class Playback {
  readonly mediaQueue: MediaQueueRepository;
  mediaLock = false;
  current: QueueItem | null = null;
  queueSuspended: boolean;
  volume = settings.volume;
  musicVolume = settings.musicVolume;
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
  onVideoNext?: () => Promise<void> | void;

  constructor(mediaQueue: MediaQueueRepository = sharedMediaQueue) {
    this.mediaQueue = mediaQueue;
    this.queueSuspended = this.mediaQueue.count() > 0;
  }

  get queue(): QueueItem[] {
    return this.mediaQueue
      .entries()
      .filter(
        (record): record is Extract<MediaQueueRecord, { kind: "sound" | "music" }> =>
          record.kind === "sound" || record.kind === "music",
      )
      .map(toQueueItem);
  }

  set queue(items: QueueItem[]) {
    this.mediaQueue.replaceAll(items.map(toQueueRecord));
  }

  private emitQueueUpdated() {
    this.onChange?.("playback.queue.updated", this.mediaQueue.listAll());
  }

  enqueue(item: QueueItem) {
    if (item.musicId && this.queue.length >= MUSIC_MAX_QUEUE_SIZE)
      throw Object.assign(new Error("Fila de músicas cheia"), { statusCode: 409 });
    if (item.musicId) recordMusicQueued(db, item);
    else recordSoundQueued(db, item);
    this.queueSuspended = !ts.status.connected;
    this.mediaQueue.add(toQueueRecord(item));
    this.emitQueueUpdated();
    if (this.current) this.prefetchNext();
    void this.next();

    return item;
  }

  advanceFromQueue() {
    this.queueSuspended = !ts.status.connected;
    void this.next();
  }

  removeFromQueue(id: string) {
    const removed = this.mediaQueue.remove(id);
    if (removed?.kind === "music") finishMusic(db, removed.id, "cancelled");
    else if (removed?.kind === "sound") finishSound(db, removed.id, "cancelled");
    this.syncPrefetch();
    this.emitQueueUpdated();

    return removed;
  }

  clearQueue() {
    const removed = this.mediaQueue.clear();

    for (const item of removed) {
      if (item.kind === "music") finishMusic(db, item.id, "cancelled");
      else if (item.kind === "sound") finishSound(db, item.id, "cancelled");
    }

    this.syncPrefetch();
    this.emitQueueUpdated();

    return removed;
  }

  reorderQueue(ids: string[]) {
    this.mediaQueue.reorder(ids);
    this.syncPrefetch();
    this.emitQueueUpdated();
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
    const head = this.mediaQueue.peek();
    const item = head?.kind === "music" ? toQueueItem(head) : undefined;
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
    if (this.mediaLock || this.queueSuspended || this.current) return;

    const head = this.mediaQueue.peek();
    if (!head) return;

    if (head.kind === "video") {
      this.clearPrefetch();
      void Promise.resolve(this.onVideoNext?.()).catch(() => {});

      return;
    }

    const popped = this.mediaQueue.takeIf(
      (record) => record.kind === "sound" || record.kind === "music",
    );
    if (!popped || popped.kind === "video") return;

    const item = toQueueItem(popped);
    this.current = item;
    this.stopped = false;
    this.paused = false;
    this.progress = item.seekMs || 0;

    let completed = false;
    if (item.musicId) {
      recordMusicQueued(db, item);
      markMusicPlaying(db, item.id);
    } else {
      recordSoundQueued(db, item);
      markSoundPlaying(db, item.id, ts.status.channelId);
    }

    this.emitQueueUpdated();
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
    else finishSound(db, item.id, "completed");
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
      finishSound(
        db,
        item.id,
        interrupted ? "cancelled" : "error",
        interrupted ? undefined : message,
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
      this.mediaQueue.add(toQueueRecord(this.restartItem), true);
      this.restartItem = null;
    } else if (completed && this.repeat !== "off") {
      const again = { ...item, id: randomUUID(), seekMs: 0 };
      this.mediaQueue.add(toQueueRecord(again), this.repeat === "one");
    }

    if (!this.mediaQueue.count()) this.clearPrefetch();
    this.emitQueueUpdated();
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
    this.mediaQueue.shuffle();
    this.syncPrefetch();
    this.emitQueueUpdated();
  }

  seek(ms: number) {
    if (!this.current || !Number.isFinite(ms) || ms < 0) throw new Error("Posição inválida");
    this.restartItem = { ...this.current, seekMs: Math.floor(ms) };
    this.stop();
  }

  previous() {
    if (!this.previousItem) throw new Error("Nenhum áudio anterior");
    this.mediaQueue.add(toQueueRecord({ ...this.previousItem, id: randomUUID(), seekMs: 0 }), true);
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
    settingsService.update({ volume: this.volume });
    this.onChange?.("playback.volume.changed", this.volume);
  }

  setMusicVolume(value: number) {
    if (!Number.isInteger(value) || value < 0 || value > 100)
      throw new Error("Volume da música deve estar entre 0 e 100");
    this.musicVolume = value;
    settingsService.update({ musicVolume: value });
    this.onChange?.("playback.music_volume.changed", value);
  }
}

export const playback = new Playback();
