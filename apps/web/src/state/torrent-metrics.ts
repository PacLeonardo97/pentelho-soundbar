import type { TorrentMetrics } from "@soundbot/shared";
import { create } from "zustand";

export const useTorrentMetrics = create<{
  videoId: string | null;
  metrics: TorrentMetrics | null;
  clear: () => void;
  update: (videoId: string, metrics: TorrentMetrics) => void;
}>((set) => ({
  videoId: null,
  metrics: null,
  clear: () => set({ videoId: null, metrics: null }),
  update: (videoId, metrics) => set({ videoId, metrics }),
}));
