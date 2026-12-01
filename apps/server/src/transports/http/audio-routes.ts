import { randomUUID } from "node:crypto";

import { z } from "zod";

import { AudioRepository } from "../../modules/audio/repositories/audio-repository.js";
import type { VideoPlaybackService } from "../../modules/video/services/video-playback-service.js";
import { execute, id, validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
export function registerAudioRoutes(
  { app, db, playback }: ApplicationContext,
  getVideoPlayback?: () => VideoPlaybackService | undefined,
) {
  const repository = new AudioRepository(db);

  app.post("/api/commands/:id/execute", async (req) => {
    const p = validate(id, req.params);

    return execute(repository.selectCommands().get(p.id), "web", "web");
  });
  function queueDisplay(item: typeof playback.current) {
    if (!item) return null;

    const title = item.musicId
      ? (repository.selectMusicTracks().get(item.musicId) as { title: string } | undefined)?.title
      : (repository.selectSounds().get(item.soundId) as { name: string } | undefined)?.name;

    return { ...item, title: title || "Áudio indisponível" };
  }

  app.get("/api/playback/status", async () => ({
    current: queueDisplay(playback.current),
    progressMs: playback.progress,
    volume: playback.volume,
    musicVolume: playback.musicVolume,
    paused: playback.paused,
    repeat: playback.repeat,
  }));
  app.get("/api/playback/queue", async () => playback.mediaQueue.listAll());
  app.post("/api/playback/play", async (req) => {
    const b = validate(z.object({ soundId: z.number().int().positive() }), req.body);
    if (!repository.selectSounds2().get(b.soundId))
      throw Object.assign(new Error("Som não encontrado"), { statusCode: 404 });

    return playback.enqueue({
      id: randomUUID(),
      soundId: b.soundId,
      requestedBy: "web",
      source: "web",
    });
  });
  app.post("/api/playback/stop", async () => {
    if (playback.current) playback.stop();
    else if (getVideoPlayback?.()?.status.currentVideo) await getVideoPlayback()?.stop();
    else playback.stop();

    return { ok: true };
  });
  app.post("/api/playback/skip", async () => {
    if (playback.current) playback.skip();
    else if (getVideoPlayback?.()?.status.currentVideo) await getVideoPlayback?.()?.next();
    else if (playback.mediaQueue.peek()?.kind === "video") await getVideoPlayback?.()?.next();
    else playback.skip();

    return { ok: true };
  });
  app.post("/api/playback/pause", async () => {
    playback.pause();

    return { paused: playback.paused };
  });
  app.post("/api/playback/resume", async () => {
    playback.resume();

    return { paused: playback.paused };
  });
  app.post("/api/playback/shuffle", async () => {
    playback.shuffle();

    return { ok: true };
  });
  app.post("/api/playback/previous", async () => {
    playback.previous();

    return { ok: true };
  });
  app.post("/api/playback/repeat", async () => ({ repeat: playback.cycleRepeat() }));
  app.post("/api/playback/seek", async (req) => {
    const b = validate(z.object({ positionMs: z.number().int().min(0).max(86_400_000) }), req.body);
    playback.seek(b.positionMs);

    return { ok: true };
  });
  app.post("/api/playback/volume", async (req) => {
    const b = validate(z.object({ volume: z.number().int().min(0).max(100) }), req.body);
    playback.setVolume(b.volume);

    return { volume: playback.volume };
  });
  app.post("/api/music/volume", async (req) => {
    const b = validate(z.object({ volume: z.number().int().min(0).max(100) }), req.body);
    playback.setMusicVolume(b.volume);

    return { volume: playback.musicVolume };
  });
  app.delete("/api/playback/queue", async () => {
    playback.clearQueue();

    return { ok: true };
  });
  app.delete("/api/playback/queue/:id", async (req) => {
    const p = validate(z.object({ id: z.string().uuid() }), req.params);
    playback.removeFromQueue(p.id);

    return { ok: true };
  });
}
