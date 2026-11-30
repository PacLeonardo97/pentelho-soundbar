import { z } from "zod";

import { HistoryRepository } from "../../modules/music/repositories/history-repository.js";
import { validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
import { PaginationHandler } from "../../shared/pagination-handler.js";
export function registerSettingsRoutes({
  app,
  db,
  env,
  playback,
  autoChannel,
}: ApplicationContext) {
  const history = new HistoryRepository(db);
  app.get("/api/history", async (req) => history.paginate(new PaginationHandler(req.query)));
  app.get("/api/settings", async () => ({
    botName: env.name,
    host: env.host,
    port: env.port,
    channel: env.channel,
    volume: playback.volume,
    musicVolume: playback.musicVolume,
    prefix: env.prefix,
    maxUploadMb: env.maxUpload / 1048576,
    maxDurationSeconds: env.maxDuration,
  }));

  const autoChannelSettingsSchema = z
    .object({
      enabled: z.boolean(),
      idleTimeoutSeconds: z.number().int().min(10).max(86400),
      joinDelaySeconds: z.number().int().min(0).max(3600),
      pollIntervalSeconds: z.number().int().min(1).max(3600),
      disconnectWhenEmpty: z.boolean(),
      selectionStrategy: z.enum(["most_users", "first_available"]),
      ignoredChannels: z.array(z.string().trim().min(1).max(200)).max(200),
      ignoredUids: z.array(z.string().trim().min(1).max(200)).max(200),
      resumePlaybackOnReconnect: z.boolean(),
    })
    .strict();
  app.get("/api/auto-channel/settings", async () => autoChannel.settings);
  app.patch("/api/auto-channel/settings", async (req) =>
    autoChannel.update(validate(autoChannelSettingsSchema, req.body)),
  );
  app.get("/api/auto-channel/status", async () => autoChannel.status());
}
