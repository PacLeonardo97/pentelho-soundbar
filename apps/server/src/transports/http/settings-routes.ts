import { autoChannelSchema, settings, settingsSchema } from "../../config/settings.js";
import { settingsService } from "../../infrastructure/database/connection.js";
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
    ...settings,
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

  app.patch("/api/settings", async (req) => {
    const input = validate(settingsSchema.partial(), req.body);
    const next = settingsService.update(input);
    if (input.volume !== undefined) playback.setVolume(input.volume);
    if (input.musicVolume !== undefined) playback.setMusicVolume(input.musicVolume);

    return next;
  });

  app.get("/api/auto-channel/settings", async () => autoChannel.settings);
  app.patch("/api/auto-channel/settings", async (req) =>
    autoChannel.update(validate(autoChannelSchema, req.body)),
  );
  app.get("/api/auto-channel/status", async () => autoChannel.status());
}
