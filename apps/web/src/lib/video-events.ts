import type { QueryClient } from "@tanstack/react-query";

import { usePlaybackTimeline } from "../state/playback-timeline";
import { useTorrentMetrics } from "../state/torrent-metrics";
import type { VideoStatus } from "../types/video";
import { applyTorrentMetrics } from "./torrent-events";

export function applyVideoEvent(client: QueryClient, type: string, payload: unknown) {
  if (!type.startsWith("video:")) return false;

  if (type === "video:torrent") {
    applyTorrentMetrics(payload);

    return true;
  }

  if (type === "video:stopped") useTorrentMetrics.getState().clear();

  const refresh = (key: string) => void client.invalidateQueries({ queryKey: [key] });
  if (type === "video:progress") {
    const progress = payload as {
      videoId?: string;
      position?: number;
      duration?: number | null;
    } | null;
    if (progress && typeof progress.position === "number" && Number.isFinite(progress.position)) {
      const position = progress.position;

      if (typeof progress.videoId === "string")
        usePlaybackTimeline.getState().videoTick(progress.videoId, position);
    }
  } else if (type === "video:state" || type === "video:viewers") {
    applyState(client, type, payload);
  } else if (type === "video:library:updated") {
    refresh("/videos");
    refresh("/videos/search");
  } else if (type === "video:queue") {
    refresh("/queue");
    refresh("/videos/queue");
  } else {
    refresh("/videos/player");
    refresh("/queue");
    refresh("/videos/queue");
    refresh("/videos/history");
    refresh("/history");
  }

  return true;
}

function applyState(client: QueryClient, type: string, payload: unknown) {
  const refresh = (key: string) => void client.invalidateQueries({ queryKey: [key] });
  const status = payload as Partial<VideoStatus> | null;
  if (status && type === "video:state" && status.state && "currentVideo" in status)
    client.setQueryData<VideoStatus>(["/videos/player"], (old) =>
      old
        ? {
            ...old,
            ...status,
            torrent: status.currentVideo?.provider === "torrent" ? status.torrent : undefined,
            receivedAt: Date.now(),
          }
        : old,
    );
  else if (status && type === "video:viewers")
    client.setQueryData<VideoStatus>(["/videos/player"], (old) =>
      old ? { ...old, viewers: status.viewers ?? null } : old,
    );
  else refresh("/videos/player");
}
