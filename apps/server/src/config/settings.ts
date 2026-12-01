import { z } from "zod";

import { musicSettingsDefaults } from "./defaults/music.defaults.js";
import { soundboardSettingsDefaults } from "./defaults/soundboard.defaults.js";
import { autoChannelDefaults, teamspeakDefaults } from "./defaults/teamspeak.defaults.js";
import { ttsDefaults } from "./defaults/tts.defaults.js";
import { videoSettingsDefaults } from "./defaults/video.defaults.js";

export const settingsDefaults = {
  ...teamspeakDefaults,
  ...soundboardSettingsDefaults,
  ...musicSettingsDefaults,
  ...ttsDefaults,
  ...videoSettingsDefaults,
};

const volume = z.number().int().min(0).max(100);
export const settingsSchema = z
  .object({
    botName: z.string().trim().min(1).max(100),
    channel: z.string().max(200),
    volume,
    musicVolume: volume,
    prefix: z.string().trim().min(1).max(50),
    ttsEnabled: z.boolean(),
    ttsProvider: z.string().max(100),
    ttsLanguage: z.string().min(1).max(30),
    musicEnabled: z.boolean(),
    youtubeEnabled: z.boolean(),
    youtubeMusicEnabled: z.boolean(),
    spotifyEnabled: z.boolean(),
    spotifyMarket: z.string().regex(/^[A-Z]{2}$/),
    torrentEnabled: z.boolean(),
    videoEnabled: z.boolean(),
    videoLocalEnabled: z.boolean(),
    videoYoutubeEnabled: z.boolean(),
    videoMaxStorageSizeGb: z.number().int().min(1).max(100000),
  })
  .strict();
export const autoChannelSchema = z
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
export type ApplicationSettings = z.infer<typeof settingsSchema>;
export const settings: ApplicationSettings = settingsSchema.parse(settingsDefaults);
export const autoSettings = autoChannelSchema.parse(autoChannelDefaults);
