import type { FastifyInstance } from "fastify";

import type { AutoChannelManager } from "../auto-channel.js";
import type { db, env, playback, ts } from "../core.js";
export type ApplicationContext = {
  app: FastifyInstance;
  db: typeof db;
  env: typeof env;
  ts: typeof ts;
  playback: typeof playback;
  autoChannel: AutoChannelManager;
  broadcast: (type: string, payload: unknown) => void;
};
