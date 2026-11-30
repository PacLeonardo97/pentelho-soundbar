import { autoChannelSchema, settings, settingsSchema } from "../../config/settings.js";
import { settingsService } from "../../infrastructure/database/connection.js";
import { validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
export function registerSettingsRoutes({ app, env, playback, autoChannel }: ApplicationContext) {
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
