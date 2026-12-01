// Compatibility exports for existing integrations.
export { env } from "./config/environment.js";
export { db } from "./infrastructure/database/connection.js";
export { Playback, playback, type QueueItem } from "./modules/audio/playback.js";
export { MediaQueueRepository } from "./modules/queue/media-queue-repository.js";
export { type Message, TeamSpeak, ts } from "./modules/teamspeak/teamspeak.js";
