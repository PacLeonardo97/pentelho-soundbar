import { join } from "node:path";

import { STORAGE_LAYOUT } from "./constants/storage.constants.js";
import { environment } from "./env.js";
import { connectionOverrides, operational } from "./operational.js";
import { settings } from "./settings.js";
import { storagePath } from "./storage-paths.js";

export const dataPath = storagePath(environment.DATA_PATH, "data");
export const env = {
  db: join(dataPath, STORAGE_LAYOUT.database, STORAGE_LAYOUT.databaseFile),
  sounds: join(dataPath, STORAGE_LAYOUT.sounds),
  identity: join(dataPath, STORAGE_LAYOUT.identity),
  get host() {
    return connectionOverrides.host ?? environment.TS_HOST;
  },
  get port() {
    return connectionOverrides.port ?? environment.TS_PORT;
  },
  password: environment.TS_PASSWORD,
  channelPassword: environment.TS_CHANNEL_PASSWORD,
  get name() {
    return settings.botName;
  },
  get channel() {
    return settings.channel;
  },
  get prefix() {
    return settings.prefix;
  },
  get maxUpload() {
    return operational.MAX_UPLOAD_SIZE_MB * 1024 * 1024;
  },
  get maxDuration() {
    return operational.MAX_AUDIO_DURATION_SECONDS;
  },
};
