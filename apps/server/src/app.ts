import cookie from "@fastify/cookie";
import multipart from "@fastify/multipart";
import rateLimit from "@fastify/rate-limit";
import swagger from "@fastify/swagger";
import swaggerUi from "@fastify/swagger-ui";
import websocket from "@fastify/websocket";
import Fastify from "fastify";

import { AutoChannelManager, closeQuerySession } from "./auto-channel.js";
import { environment } from "./config/env.js";
import { db, env, playback, ts } from "./core.js";
import { createAuth } from "./modules/auth/auth-service.js";
import { registerChatHandler } from "./modules/teamspeak/chat-handler.js";
import { registerVideoModule } from "./modules/video/index.js";
import type { VideoPlaybackService } from "./modules/video/services/video-playback-service.js";
import { registerAudioRoutes } from "./transports/http/audio-routes.js";
import { registerAuthRoutes } from "./transports/http/auth-routes.js";
import { registerEventsRoutes } from "./transports/http/events-routes.js";
import { registerHistoryRoutes } from "./transports/http/history-routes.js";
import { registerMusicRoutes } from "./transports/http/music-routes.js";
import { swaggerOptions, swaggerUiOptions } from "./transports/http/openapi/index.js";
import { registerQueueRoutes } from "./transports/http/queue-routes.js";
import { registerSettingsRoutes } from "./transports/http/settings-routes.js";
import { registerSoundboardRoutes } from "./transports/http/soundboard-routes.js";
import { registerTeamspeakRoutes } from "./transports/http/teamspeak-routes.js";
import { NotificationHub } from "./transports/websocket/hub.js";
import { registerWebSocket } from "./transports/websocket/routes.js";
export async function createApp() {
  console.log("ajuste");

  const app = Fastify({
    logger: {
      level: environment.LOG_LEVEL,
      redact: ["req.headers.authorization", "req.headers.cookie"],
    },
    bodyLimit: env.maxUpload + 1024,
  });
  await app.register(cookie);
  await app.register(rateLimit, { max: 120, timeWindow: "1 minute" });
  await app.register(multipart, {
    limits: { fileSize: env.maxUpload, files: 10 },
  });
  await app.register(websocket);
  await app.register(swagger, swaggerOptions);
  await app.register(swaggerUi, swaggerUiOptions);

  const { auth, sessions } = createAuth(db);
  let videoStream: VideoPlaybackService | undefined;
  const hub = new NotificationHub();
  const wsClients = hub.clients;
  const broadcast = hub.publish;
  const autoChannel = new AutoChannelManager();
  ts.onChange = (type, payload) => {
    if (type.startsWith("bot.")) app.log.info({ type, payload }, "bot");
    broadcast(type, payload);
  };

  playback.onChange = (type, payload) => {
    if (type === "playback.queue.updated") {
      broadcast("queue.updated", {});
      broadcast("video:queue", {});
    }

    if (type === "playback.music_volume.changed") videoStream?.syncVolume(Number(payload));
    if (
      [
        "playback.finished",
        "playback.started",
        "playback.queue.updated",
        "playback.error",
      ].includes(type)
    )
      broadcast("history.updated", {});
    broadcast(type, payload);
  };

  playback.onVideoNext = () => {
    void videoStream?.next().catch(() => {});
  };

  autoChannel.onEvent = (type, payload) => {
    // app.log.info({ type, payload }, "auto channel");
    broadcast(type, payload);
  };

  app.setErrorHandler((error, req, reply) => {
    req.log.error(error);

    const err = error as Error & { statusCode?: number };
    reply.code(err.statusCode || 500).send({ error: err.message });
  });
  app.get("/api/health", async () => ({ ok: true }));
  app.get("/api/ready", async () => ({
    ok: true,
    database: !!db.prepare("SELECT 1").get(),
  }));
  registerAuthRoutes(app, { auth, sessions }, db);
  registerWebSocket({ app, auth, wsClients, ts, autoChannel });
  app.addHook("preHandler", async (req) => {
    if (
      req.url.startsWith("/api/") &&
      !["/api/health", "/api/ready", "/api/auth/login"].includes(req.url)
    ) {
      const session = auth(req);
      if (
        req.method === "PATCH" &&
        ["/api/settings", "/api/auto-channel/settings"].includes(req.url.split("?")[0]) &&
        session.role !== "admin"
      )
        throw Object.assign(new Error("Permissão de administrador necessária"), {
          statusCode: 403,
        });
    }
  });
  registerTeamspeakRoutes({ app, db, env, ts, playback, autoChannel, broadcast });
  registerSoundboardRoutes({ app, db, env, ts, playback, autoChannel, broadcast });
  registerAudioRoutes({ app, db, env, ts, playback, autoChannel, broadcast }, () => videoStream);
  registerQueueRoutes({ app, db, env, ts, playback, autoChannel, broadcast });
  registerHistoryRoutes({ app, db, env, ts, playback, autoChannel, broadcast });
  registerSettingsRoutes({ app, db, env, ts, playback, autoChannel, broadcast });
  registerMusicRoutes({ app, db, env, ts, playback, autoChannel, broadcast });
  registerEventsRoutes({ app, db, env, ts, playback, autoChannel, broadcast });

  await app.register(async (videoApp) => {
    videoApp.setErrorHandler((error, req, reply) => {
      req.log.error(error);

      const failure = error as Error & { code?: string; statusCode?: number };
      const fsCodes = new Set([
        "ENOENT",
        "EACCES",
        "EPERM",
        "ENOSPC",
        "EISDIR",
        "ENOTDIR",
        "EIO",
        "EROFS",
        "EXDEV",
        "EMFILE",
        "ENFILE",
      ]);
      const filesystemError = Boolean(failure.code && fsCodes.has(failure.code));
      const status = failure.code === "ENOSPC" ? 507 : failure.statusCode || 500;
      reply.code(status).send({
        error: filesystemError ? "Falha no armazenamento de vídeos" : failure.message,
      });
    });
    videoStream = await registerVideoModule(
      videoApp,
      db,
      (type, payload) => {
        if (!["video:progress", "video:torrent"].includes(type))
          app.log.info({ type, payload }, "video");
        broadcast(type, payload);
        if (
          [
            "video:published",
            "video:ended",
            "video:stopped",
            "video:error",
            "video:started",
          ].includes(type)
        )
          broadcast("history.updated", {});
      },
      undefined,
      undefined,
      playback.prefetch,
    );
    videoStream.onAudioNext = () => {
      playback.advanceFromQueue();
    };

    videoStream.isAudioActive = () => Boolean(playback.current);
    videoStream.onQueueChanged = () => {
      playback.syncPrefetch();
    };
  });
  registerChatHandler(
    { app, db, env, ts, playback, autoChannel, broadcast },
    async (input, request) => {
      if (!videoStream) throw new Error("Módulo de vídeo não inicializado");
      await videoStream.playInput(input, request);
    },
    () => videoStream,
  );

  app.addHook("onClose", async () => {
    autoChannel.stop();
    closeQuerySession();
    playback.suspendForIdle();
    await ts.disconnect();
    hub.close();
  });

  return { app, autoChannel };
}
