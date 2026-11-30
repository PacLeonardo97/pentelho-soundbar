import { join } from "node:path";

import { STORAGE_LAYOUT } from "./constants/storage.constants.js";
import { VIDEO_MAX_CONCURRENT_STREAMS, VIDEO_SEARCH_LIMIT } from "./constants/video.constants.js";
import type { StreamingQuality } from "./defaults/video.defaults.js";
import { environment } from "./env.js";
import { dataPath } from "./environment.js";
import { operational } from "./operational.js";
import { settings } from "./settings.js";

export const videoConfig = {
  get quality(): StreamingQuality {
    return {
      width: operational.VIDEO_DEFAULT_WIDTH,
      height: operational.VIDEO_DEFAULT_HEIGHT,
      fps: operational.VIDEO_DEFAULT_FPS,
      bitrateKbps: operational.VIDEO_DEFAULT_BITRATE_KBPS,
      audioBitrateKbps: operational.VIDEO_AUDIO_BITRATE_KBPS,
    };
  },
  get VIDEO_ENABLED() {
    return settings.videoEnabled;
  },
  get VIDEO_LOCAL_ENABLED() {
    return settings.videoLocalEnabled;
  },
  get VIDEO_YOUTUBE_ENABLED() {
    return settings.videoYoutubeEnabled;
  },
  get VIDEO_MAX_STORAGE_SIZE_GB() {
    return settings.videoMaxStorageSizeGb;
  },
  VIDEOS_PATH: join(dataPath, STORAGE_LAYOUT.videos),
  VIDEO_THUMBNAILS_PATH: join(dataPath, STORAGE_LAYOUT.thumbnails),
  get VIDEO_MAX_UPLOAD_SIZE_MB() {
    return operational.VIDEO_MAX_UPLOAD_SIZE_MB;
  },
  get VIDEO_DEFAULT_WIDTH() {
    return operational.VIDEO_DEFAULT_WIDTH;
  },
  get VIDEO_DEFAULT_HEIGHT() {
    return operational.VIDEO_DEFAULT_HEIGHT;
  },
  get VIDEO_DEFAULT_FPS() {
    return operational.VIDEO_DEFAULT_FPS;
  },
  get VIDEO_DEFAULT_BITRATE_KBPS() {
    return operational.VIDEO_DEFAULT_BITRATE_KBPS;
  },
  get VIDEO_AUDIO_BITRATE_KBPS() {
    return operational.VIDEO_AUDIO_BITRATE_KBPS;
  },
  get VIDEO_BUFFER_SECONDS() {
    return operational.VIDEO_BUFFER_SECONDS;
  },
  get VIDEO_SEARCH_TIMEOUT_SECONDS() {
    return operational.VIDEO_SEARCH_TIMEOUT_SECONDS;
  },
  get VIDEO_STREAM_TIMEOUT_SECONDS() {
    return operational.VIDEO_STREAM_TIMEOUT_SECONDS;
  },
  VIDEO_MAX_CONCURRENT_STREAMS,
  VIDEO_SEARCH_LIMIT,
  WEBRTC_STUN_URL: environment.WEBRTC_STUN_URL,
  WEBRTC_TURN_URL: environment.WEBRTC_TURN_URL,
  WEBRTC_TURN_USERNAME: environment.WEBRTC_TURN_USERNAME,
  WEBRTC_TURN_PASSWORD: environment.WEBRTC_TURN_PASSWORD,
};
