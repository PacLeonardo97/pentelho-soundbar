import { z } from "zod";

import { storagePath } from "./storage-paths.js";

const flag = z.enum(["true", "false"]).transform((value) => value === "true");
const integer = (fallback: number, min = 1, max = Number.MAX_SAFE_INTEGER) =>
  z.coerce.number().int().min(min).max(max).default(fallback);
const schema = z.object({
  VIDEO_ENABLED: flag.default(false),
  VIDEO_LOCAL_ENABLED: flag.default(true),
  VIDEO_YOUTUBE_ENABLED: flag.default(true),
  VIDEOS_PATH: z.string().min(1).default("./data/videos"),
  VIDEO_THUMBNAILS_PATH: z.string().min(1).default("./data/video-thumbnails"),
  VIDEO_MAX_UPLOAD_SIZE_MB: integer(2048, 1, 2048),
  VIDEO_MAX_STORAGE_SIZE_GB: integer(50),
  VIDEO_DEFAULT_WIDTH: integer(1280, 16, 3840),
  VIDEO_DEFAULT_HEIGHT: integer(720, 16, 2160),
  VIDEO_DEFAULT_FPS: integer(30, 1, 60),
  VIDEO_DEFAULT_BITRATE_KBPS: integer(2000, 64, 20000),
  VIDEO_AUDIO_BITRATE_KBPS: integer(128, 16, 512),
  VIDEO_MAX_CONCURRENT_STREAMS: integer(1, 1, 1),
  VIDEO_BUFFER_SECONDS: integer(2, 1, 10),
  VIDEO_SEARCH_LIMIT: integer(10, 1, 100),
  VIDEO_SEARCH_TIMEOUT_SECONDS: integer(10, 1, 120),
  VIDEO_STREAM_TIMEOUT_SECONDS: integer(30, 1, 120),
  WEBRTC_STUN_URL: z
    .string()
    .regex(/^(?:stuns?:[^\s]+)?$/)
    .default(""),
  WEBRTC_TURN_URL: z
    .string()
    .regex(/^(?:turns?:[^\s]+)?$/)
    .default(""),
  WEBRTC_TURN_USERNAME: z.string().default(""),
  WEBRTC_TURN_PASSWORD: z.string().default(""),
});
const parsed = schema.parse(process.env);
export const videoConfig = {
  ...parsed,
  VIDEOS_PATH: storagePath(parsed.VIDEOS_PATH, "data/videos"),
  VIDEO_THUMBNAILS_PATH: storagePath(parsed.VIDEO_THUMBNAILS_PATH, "data/video-thumbnails"),
};
