import type { TorrentMetrics } from "@soundbot/shared";
import { z } from "zod";
import { create } from "zustand";

export interface PrefetchStatus {
  itemId: string;
  kind: "video" | "music" | "sound" | string;
  provider: string;
  status: "preparing" | "buffering" | "ready" | "error" | string;
  bufferedBytes: number;
  targetBytes: number | null;
  resolution?: string | null;
  fps?: number | null;
  torrent?: TorrentMetrics | null;
}

const torrentSchema = z.object({
  peers: z.number().int().nonnegative(),
  downloadBytesPerSecond: z.number().finite().nonnegative(),
  receivedBytes: z.number().finite().nonnegative(),
  bufferBytes: z.number().finite().nonnegative(),
  bufferSeconds: z.number().finite().nonnegative().nullable(),
  temporaryBytes: z.number().finite().nonnegative(),
  cacheBytes: z.number().finite().nonnegative(),
  swarm: z.string(),
});

const prefetchSchema = z.object({
  itemId: z.string(),
  kind: z.string(),
  provider: z.string(),
  status: z.string(),
  bufferedBytes: z.number().finite().nonnegative(),
  targetBytes: z.number().finite().nonnegative().nullable().optional(),
  resolution: z.string().nullable().optional(),
  fps: z.number().int().nonnegative().nullable().optional(),
  torrent: torrentSchema.nullable().optional(),
});

export const usePrefetchStatus = create<{
  prefetch: PrefetchStatus | null;
  update: (prefetch: PrefetchStatus) => void;
  clear: () => void;
}>((set) => ({
  prefetch: null,
  update: (prefetch) => set({ prefetch }),
  clear: () => set({ prefetch: null }),
}));

export function applyPrefetchStatus(payload: unknown) {
  if (payload === null || payload === undefined) {
    usePrefetchStatus.getState().clear();

    return;
  }

  const parsed = prefetchSchema.safeParse(payload);
  if (parsed.success) {
    usePrefetchStatus.getState().update({
      ...parsed.data,
      targetBytes: parsed.data.targetBytes ?? null,
    });
  }
}
