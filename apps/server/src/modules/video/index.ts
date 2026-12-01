import type Database from "better-sqlite3";
import type { FastifyInstance } from "fastify";
import { z } from "zod";

import { videoConfig as config } from "../../config/video.js";
import { validate } from "../../shared/application.js";
import { PaginationHandler } from "../../shared/pagination-handler.js";
import type { MediaPrefetchService } from "../queue/media-prefetch-service.js";
import { SettingsRepository } from "../settings/repositories/settings-repository.js";
import { LocalVideoProvider } from "./providers/local-video-provider.js";
import { YouTubeVideoProvider } from "./providers/youtube-video-provider.js";
import { VideoCollectionsRepository } from "./repositories/video-collections-repository.js";
import { publicVideo, VideoRepository } from "./repositories/video-repository.js";
import { VideoLibraryService } from "./services/video-library-service.js";
import { VideoPlaybackService } from "./services/video-playback-service.js";
import { VideoStreamService } from "./services/video-stream-service.js";
import { DhtNodeRepository } from "./torrent/dht-node-repository.js";
import { TorrentEngine } from "./torrent/engine.js";
import { TorrentVideoProvider } from "./torrent/provider.js";
import { secureClient } from "./torrent/sdk.js";
import { TorrentSourceRepository } from "./torrent/source-repository.js";

const videoInput = z.union([
  z.object({ provider: z.literal("local").default("local"), videoId: z.string().uuid() }).strict(),
  z.object({ provider: z.literal("youtube"), sourceUrl: z.string().url().max(2048) }).strict(),
  z.object({ provider: z.literal("torrent"), videoId: z.string().uuid() }).strict(),
  z
    .object({
      provider: z.literal("torrent"),
      resolutionId: z.string().uuid(),
      fileIndex: z.number().int().min(-1).optional(),
      title: z.string().trim().min(1).max(200).optional(),
      description: z.string().max(5000).optional(),
    })
    .strict(),
]);
const identifier = z.object({ id: z.string().uuid() });
export async function registerVideoModule(
  app: FastifyInstance,
  db: Database.Database,
  notify: (type: string, payload: unknown) => void,
  youtube = new YouTubeVideoProvider(),
  torrentProvider?: TorrentVideoProvider,
  prefetch?: MediaPrefetchService,
) {
  const repository = new VideoRepository(db),
    service = new VideoLibraryService(repository, new LocalVideoProvider(), notify);
  if (config.VIDEO_LOCAL_ENABLED) await service.initialize();

  const enabled = () => {
    if (!config.VIDEO_LOCAL_ENABLED)
      throw Object.assign(new Error("Biblioteca de vídeos desativada"), { statusCode: 503 });
  };

  const torrent =
    torrentProvider ??
    new TorrentVideoProvider(
      new TorrentSourceRepository(db),
      new TorrentEngine(secureClient, undefined, app.log, new DhtNodeRepository(db)),
      app.log,
    );
  await torrent.initialize();

  const collections = new VideoCollectionsRepository(db);
  const stream = new VideoStreamService(
    repository,
    (type, payload) => {
      playback.handleEvent(type, payload);
      notify(type, payload);
    },
    youtube,
    torrent,
    prefetch,
    app.log,
  );
  const playback = new VideoPlaybackService(
    stream,
    repository,
    collections,
    youtube,
    new SettingsRepository(db),
    notify,
    torrent,
    prefetch,
  );

  prefetch?.attachVideo({
    isActive: () => stream.isActive,
    prefetch: (video, signal) => stream.prefetchMedia(video, signal),
  });

  stream.onEnded = () => playback.ended();
  app.addHook("onClose", async () => {
    prefetch?.clear();
    prefetch?.attachVideo(undefined);
    await stream.stop();
    await torrent.closeAll();
  });

  app.get("/api/videos/queue", async (req) => collections.queue(new PaginationHandler(req.query)));
  app.get("/api/videos/history", async (req) =>
    collections.history(new PaginationHandler(req.query)),
  );
  app.get("/api/videos", async (req) => {
    return repository.list(new PaginationHandler(req.query));
  });
  app.get("/api/videos/search", async (req) => {
    const input = validate(
      z.object({
        q: z.string().trim().min(1).max(200),
        provider: z.enum(["local", "youtube"]).default("local"),
      }),
      req.query,
    );
    const pagination = new PaginationHandler(req.query);
    if (input.provider === "youtube") {
      const videos = await youtube.search(input.q);

      return pagination.response(
        videos.slice(pagination.offset, pagination.offset + pagination.limit),
        videos.length,
      );
    }

    enabled();

    return repository.list(pagination, input.q);
  });
  app.post(
    "/api/videos/upload",
    { bodyLimit: config.VIDEO_MAX_UPLOAD_SIZE_MB * 1024 ** 2 + 1024 ** 2 },
    async (req) => {
      enabled();

      const file = await req.file({
        limits: { fileSize: config.VIDEO_MAX_UPLOAD_SIZE_MB * 1024 ** 2, files: 1 },
      });
      if (!file) throw Object.assign(new Error("Arquivo obrigatório"), { statusCode: 400 });

      return service.upload(file);
    },
  );
  app.get("/api/videos/:id", async (req) => {
    enabled();

    return publicVideo(service.get(validate(identifier, req.params).id));
  });
  app.patch("/api/videos/:id", async (req) => {
    enabled();

    return service.update(
      validate(identifier, req.params).id,
      validate(
        z
          .object({
            title: z.string().trim().min(1).max(200).optional(),
            description: z.string().max(5000).optional(),
          })
          .strict(),
        req.body,
      ),
    );
  });
  app.delete("/api/videos/:id", async (req) => {
    enabled();

    return service.delete(validate(identifier, req.params).id);
  });
  app.get("/api/videos/:id/thumbnail", async (req, reply) => {
    enabled();
    reply.type("image/jpeg");

    return reply.send(service.thumbnail(validate(identifier, req.params).id));
  });
  app.get("/api/videos/player", async () => playback.status);
  app.post("/api/videos/player/play", async (req) => {
    const input = validate(videoInput, req.body);

    return playback.play(input);
  });
  app.post("/api/videos/player/seek", async (req) => {
    const input = validate(
      z.object({ position: z.number().finite().nonnegative() }).strict(),
      req.body,
    );

    return playback.seek(input.position);
  });
  app.post("/api/videos/player/volume", async (req) => {
    const input = validate(
      z.object({ volume: z.number().int().min(0).max(100) }).strict(),
      req.body,
    );

    return playback.volume(input.volume);
  });
  app.post("/api/videos/player/stop", async () => playback.stop());
  app.post("/api/videos/player/pause", async () => playback.pause());
  app.post("/api/videos/player/resume", async () => playback.resume());

  app.post("/api/videos/queue", async (req) => playback.enqueue(validate(videoInput, req.body)));
  app.post(
    "/api/videos/torrent/resolve",
    { config: { rateLimit: { max: 6, timeWindow: "1 minute" } } },
    async (req, reply) => {
      const { magnet } = validate(
        z.object({ magnet: z.string().min(1).max(8192) }).strict(),
        req.body,
      );
      const controller = new AbortController();
      const abort = () => controller.abort();
      req.raw.once("aborted", abort);

      const close = () => {
        if (!reply.raw.writableEnded) controller.abort();
      };

      reply.raw.once("close", close);
      try {
        return await torrent.metadata(magnet, new PaginationHandler(req.query), controller.signal);
      } finally {
        req.raw.removeListener("aborted", abort);
        reply.raw.removeListener("close", close);
      }
    },
  );
  app.get("/api/videos/torrent/resolutions/:id/files", async (req) =>
    torrent.files(validate(identifier, req.params).id, new PaginationHandler(req.query)),
  );
  app.patch("/api/videos/queue/reorder", async (req) =>
    playback.reorder(
      validate(z.object({ ids: z.array(z.string().uuid()).max(1000) }).strict(), req.body).ids,
    ),
  );
  app.delete("/api/videos/queue/:id", async (req) =>
    playback.remove(validate(identifier, req.params).id),
  );
  app.delete("/api/videos/queue", async () => playback.clear());
  app.post("/api/videos/player/next", async () => playback.next());
  app.post("/api/videos/player/previous", async () => playback.previous());
  app.post("/api/videos/player/shuffle", async () => playback.shuffle());
  app.post("/api/videos/player/repeat", async (req) =>
    playback.repeat(
      validate(
        z.object({ repeat: z.enum(["off", "one", "all"]).optional() }).strict(),
        req.body ?? {},
      ).repeat,
    ),
  );

  return playback;
}
