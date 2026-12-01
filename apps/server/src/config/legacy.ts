import { operationalDefaults } from "./operational.js";
export const legacySettingsKeys = {
  botName: "TS_BOT_NAME",
  channel: "TS_DEFAULT_CHANNEL",
  volume: "DEFAULT_VOLUME",
  prefix: "COMMAND_PREFIX",
  ttsEnabled: "TTS_ENABLED",
  ttsProvider: "TTS_PROVIDER",
  ttsLanguage: "TTS_LANGUAGE",
  musicEnabled: "MUSIC_ENABLED",
  musicVolume: "MUSIC_DEFAULT_VOLUME",
  youtubeEnabled: "YOUTUBE_ENABLED",
  youtubeMusicEnabled: "YOUTUBE_MUSIC_ENABLED",
  spotifyEnabled: "SPOTIFY_ENABLED",
  spotifyMarket: "SPOTIFY_MARKET",
  torrentEnabled: "TORRENT_ENABLED",
  videoEnabled: "VIDEO_ENABLED",
  videoLocalEnabled: "VIDEO_LOCAL_ENABLED",
  videoYoutubeEnabled: "VIDEO_YOUTUBE_ENABLED",
  videoMaxStorageSizeGb: "VIDEO_MAX_STORAGE_SIZE_GB",
} as const;
export const legacyAutoKeys = {
  enabled: "AUTO_CHANNEL_MANAGEMENT_ENABLED",
  idleTimeoutSeconds: "AUTO_CHANNEL_IDLE_TIMEOUT_SECONDS",
  joinDelaySeconds: "AUTO_CHANNEL_JOIN_DELAY_SECONDS",
  pollIntervalSeconds: "AUTO_CHANNEL_POLL_INTERVAL_SECONDS",
  disconnectWhenEmpty: "AUTO_CHANNEL_DISCONNECT_WHEN_EMPTY",
  selectionStrategy: "AUTO_CHANNEL_SELECTION_STRATEGY",
} as const;
export function legacyValue(value: string, fallback: unknown): unknown {
  if (typeof fallback === "boolean") {
    if (!["true", "false"].includes(value))
      throw new Error("Configuração legada booleana inválida");

    return value === "true";
  }

  return typeof fallback === "number" ? Number(value) : value;
}

/** Only retired, non-secret keys are captured for the one-way migration. */
export const legacyEnvironment = Object.fromEntries(
  [
    ...Object.values(legacySettingsKeys),
    ...Object.values(legacyAutoKeys),
    ...Object.keys(operationalDefaults),
  ].map((key) => [key, process.env[key]]),
);
