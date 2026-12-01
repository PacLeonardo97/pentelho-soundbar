import { z } from "zod";

import { musicDefaults } from "./defaults/music.defaults.js";
import { soundboardDefaults } from "./defaults/soundboard.defaults.js";
import { streamingQuality, videoDefaults } from "./defaults/video.defaults.js";

export const operationalDefaults = {
  GLOBAL_COOLDOWN_SECONDS: soundboardDefaults.globalCooldownSeconds,
  MAX_UPLOAD_SIZE_MB: soundboardDefaults.maxUploadMb,
  MAX_AUDIO_DURATION_SECONDS: soundboardDefaults.maxDurationSeconds,
  MUSIC_SEARCH_TIMEOUT_SECONDS: musicDefaults.searchTimeoutSeconds,
  MUSIC_STREAM_TIMEOUT_SECONDS: musicDefaults.streamTimeoutSeconds,
  VIDEO_MAX_UPLOAD_SIZE_MB: videoDefaults.maxUploadMb,
  VIDEO_DEFAULT_WIDTH: streamingQuality.width,
  VIDEO_DEFAULT_HEIGHT: streamingQuality.height,
  VIDEO_DEFAULT_FPS: streamingQuality.fps,
  VIDEO_DEFAULT_BITRATE_KBPS: streamingQuality.bitrateKbps,
  VIDEO_AUDIO_BITRATE_KBPS: streamingQuality.audioBitrateKbps,
  VIDEO_BUFFER_SECONDS: videoDefaults.bufferSeconds,
  VIDEO_SEARCH_TIMEOUT_SECONDS: videoDefaults.searchTimeoutSeconds,
  VIDEO_STREAM_TIMEOUT_SECONDS: videoDefaults.streamTimeoutSeconds,
};

const integer = (min: number, max: number) => z.number().int().min(min).max(max);
export const operationalSchema = z
  .object({
    GLOBAL_COOLDOWN_SECONDS: integer(0, 86400),
    MAX_UPLOAD_SIZE_MB: integer(1, 2048),
    MAX_AUDIO_DURATION_SECONDS: integer(1, 86400),
    MUSIC_SEARCH_TIMEOUT_SECONDS: integer(1, 120),
    MUSIC_STREAM_TIMEOUT_SECONDS: integer(1, 120),
    VIDEO_MAX_UPLOAD_SIZE_MB: integer(1, 2048),
    VIDEO_DEFAULT_WIDTH: integer(16, 3840),
    VIDEO_DEFAULT_HEIGHT: integer(16, 2160),
    VIDEO_DEFAULT_FPS: integer(1, 60),
    VIDEO_DEFAULT_BITRATE_KBPS: integer(64, 20000),
    VIDEO_AUDIO_BITRATE_KBPS: integer(16, 512),
    VIDEO_BUFFER_SECONDS: integer(1, 10),
    VIDEO_SEARCH_TIMEOUT_SECONDS: integer(1, 120),
    VIDEO_STREAM_TIMEOUT_SECONDS: integer(1, 120),
  })
  .strict();
/** A non-default legacy installation is preserved by an internal migration snapshot. */
export const operational = operationalSchema.parse(operationalDefaults);

export const connectionOverrideSchema = z
  .object({
    host: z
      .string()
      .trim()
      .max(255)
      .refine((value) => !value || (!value.includes("://") && !/[\s/]/.test(value)), {
        message: "Host deve conter apenas domínio ou IP",
      })
      .optional(),
    port: integer(1, 65535).optional(),
  })
  .strict();

export type ConnectionOverrides = z.infer<typeof connectionOverrideSchema>;
export const connectionOverrides: ConnectionOverrides = {};
