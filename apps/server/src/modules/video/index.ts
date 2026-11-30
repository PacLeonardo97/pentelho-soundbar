import type Database from "better-sqlite3";
import type { FastifyInstance } from "fastify";
import { z } from "zod";

import { videoConfig as config } from "../../config/video.js";
import { validate } from "../../shared/application.js";
import { PaginationHandler } from "../../shared/pagination-handler.js";
import { LocalVideoProvider } from "./providers/local-video-provider.js";
import { YouTubeVideoProvider } from "./providers/youtube-video-provider.js";
import { VideoCollectionsRepository } from "./repositories/video-collections-repository.js";
import { publicVideo, VideoRepository } from "./repositories/video-repository.js";
import { VideoLibraryService } from "./services/video-library-service.js";
import { VideoStreamService } from "./services/video-stream-service.js";

const identifier = z.object({ id: z.string().uuid() });
export async function registerVideoModule(
  app: FastifyInstance,
  db: Database.Database,
  notify: (type: string, payload: unknown) => void,
  youtube = new YouTubeVideoProvider(),
) {
  const repository = new VideoRepository(db),
    service = new VideoLibraryService(repository, new LocalVideoProvider(), notify);
  if (config.VIDEO_LOCAL_ENABLED) await service.initialize();

  const enabled = () => {
    if (!config.VIDEO_LOCAL_ENABLED)
      throw Object.assign(new Error("Biblioteca de vídeos desativada"), { statusCode: 503 });
  };

  const stream = new VideoStreamService(repository, notify, youtube);
  app.addHook("onClose", async () => {
    await stream.stop();
  });

  const collections = new VideoCollectionsRepository(db);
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
  app.get("/api/videos/player", async () => stream.status);
  app.post("/api/videos/player/play", async (req) => {
    const input = validate(
      z.union([
        z.object({ provider: z.literal("local").default("local"), videoId: z.string().uuid() }),
        z.object({ provider: z.literal("youtube"), sourceUrl: z.string().url().max(2048) }),
      ]),
      req.body,
    );

    return input.provider === "local"
      ? stream.play(input.videoId)
      : stream.play(input.sourceUrl, "youtube");
  });
  app.post("/api/videos/player/seek", async (req) => {
    const input = validate(
      z.object({ position: z.number().finite().nonnegative() }).strict(),
      req.body,
    );

    return stream.seek(input.position);
  });
  app.post("/api/videos/player/volume", async (req) => {
    const input = validate(
      z.object({ volume: z.number().finite().min(0).max(100) }).strict(),
      req.body,
    );

    return stream.volume(input.volume);
  });
  app.post("/api/videos/player/stop", async () => stream.stop());
  app.post("/api/videos/player/pause", async () => stream.pause());
  app.post("/api/videos/player/resume", async () => stream.resume());

  return stream;
}
