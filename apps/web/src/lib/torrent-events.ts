import { z } from "zod";

import { useTorrentMetrics } from "../state/torrent-metrics";

const metricsSchema = z.object({
  videoId: z.string(),
  peers: z.number().int().nonnegative(),
  downloadBytesPerSecond: z.number().nonnegative(),
  receivedBytes: z.number().nonnegative(),
  bufferBytes: z.number().nonnegative(),
  bufferSeconds: z.number().nonnegative().nullable(),
  temporaryBytes: z.number().nonnegative(),
  cacheBytes: z.number().nonnegative(),
  swarm: z.string(),
});
export function applyTorrentMetrics(payload: unknown) {
  const result = metricsSchema.safeParse(payload);
  if (result.success) useTorrentMetrics.getState().update(result.data.videoId, result.data);
}
