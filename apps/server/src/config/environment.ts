import { storagePath } from "./storage-paths.js";

export const env = {
  db: storagePath(process.env.DATABASE_PATH, "data/database/soundbot.sqlite"),
  sounds: storagePath(process.env.SOUNDS_PATH, "data/sounds"),
  identity: storagePath(process.env.IDENTITY_PATH, "data/identity"),
  host: process.env.TS_HOST || "",
  port: Number(process.env.TS_PORT || 9987),
  password: process.env.TS_PASSWORD || "",
  name: process.env.TS_BOT_NAME || "Soundboard Bot",
  channel: process.env.TS_DEFAULT_CHANNEL || "",
  channelPassword: process.env.TS_CHANNEL_PASSWORD || "",
  prefix: process.env.COMMAND_PREFIX || "/pentelho",
  maxUpload: Number(process.env.MAX_UPLOAD_SIZE_MB || 20) * 1024 * 1024,
  maxDuration: Number(process.env.MAX_AUDIO_DURATION_SECONDS || 300),
};
