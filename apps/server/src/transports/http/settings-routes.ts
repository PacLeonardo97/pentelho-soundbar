import type { z } from "zod";

import { connectionOverrideSchema, operationalSchema } from "../../config/operational.js";
import {
  type ApplicationSettings,
  autoChannelSchema,
  settings,
  settingsDefaults,
  settingsSchema,
} from "../../config/settings.js";
import { settingsService } from "../../infrastructure/database/connection.js";
import { validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";

const settingsUpdateSchema = settingsSchema
  .extend({
    host: connectionOverrideSchema.shape.host.unwrap(),
    port: connectionOverrideSchema.shape.port.unwrap(),
    maxUploadMb: operationalSchema.shape.MAX_UPLOAD_SIZE_MB,
    maxDurationSeconds: operationalSchema.shape.MAX_AUDIO_DURATION_SECONDS,
  })
  .partial()
  .strict();

type SettingsUpdateInput = z.infer<typeof settingsUpdateSchema>;

const applicationKeys = new Set<string>(Object.keys(settingsDefaults));

function splitSettingsUpdate(input: SettingsUpdateInput) {
  const application: Partial<ApplicationSettings> = {};

  for (const [key, value] of Object.entries(input))
    if (applicationKeys.has(key) && value !== undefined)
      (application as Record<string, unknown>)[key] = value;

  const operationalPatch: {
    MAX_UPLOAD_SIZE_MB?: number;
    MAX_AUDIO_DURATION_SECONDS?: number;
  } = {};
  if (input.maxUploadMb !== undefined) operationalPatch.MAX_UPLOAD_SIZE_MB = input.maxUploadMb;
  if (input.maxDurationSeconds !== undefined)
    operationalPatch.MAX_AUDIO_DURATION_SECONDS = input.maxDurationSeconds;

  const connectionPatch: { host?: string; port?: number } = {};
  if (input.host !== undefined) connectionPatch.host = input.host;
  if (input.port !== undefined) connectionPatch.port = input.port;

  return { application, operationalPatch, connectionPatch };
}

export function registerSettingsRoutes({
  app,
  env,
  playback,
  autoChannel,
  broadcast,
}: ApplicationContext) {
  const snapshot = () => ({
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
  });

  app.get("/api/settings", async () => snapshot());

  app.patch("/api/settings", async (req) => {
    const input = validate(settingsUpdateSchema, req.body);
    const { application, operationalPatch, connectionPatch } = splitSettingsUpdate(input);
    if (Object.keys(application).length > 0) settingsService.update(application);
    if (Object.keys(operationalPatch).length > 0)
      settingsService.updateOperational(operationalPatch);
    if (Object.keys(connectionPatch).length > 0) settingsService.updateConnection(connectionPatch);
    if (input.volume !== undefined) playback.setVolume(input.volume);
    if (input.musicVolume !== undefined) playback.setMusicVolume(input.musicVolume);

    const next = snapshot();
    broadcast("settings.updated", next);

    return next;
  });

  app.get("/api/auto-channel/settings", async () => autoChannel.settings);
  app.patch("/api/auto-channel/settings", async (req) =>
    autoChannel.update(validate(autoChannelSchema, req.body)),
  );
  app.get("/api/auto-channel/status", async () => autoChannel.status());
}
