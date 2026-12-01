import { z } from "zod";

import { useTorrentMetrics } from "../state/torrent-metrics";

const metricsSchema = z.object({
  videoId: z.string(),
  peers: z.number().int().nonnegative(),
  downloadBytesPerSecond: z.number().finite().nonnegative(),
  receivedBytes: z.number().finite().nonnegative(),
  bufferBytes: z.number().finite().nonnegative(),
  bufferSeconds: z.number().finite().nonnegative().nullable(),
  temporaryBytes: z.number().finite().nonnegative(),
  cacheBytes: z.number().finite().nonnegative(),
  swarm: z.string(),
});
export function applyTorrentMetrics(payload: unknown) {
  const result = metricsSchema.safeParse(payload);
  if (result.success) useTorrentMetrics.getState().update(result.data.videoId, result.data);
}
