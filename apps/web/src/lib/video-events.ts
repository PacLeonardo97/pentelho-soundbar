import type { QueryClient } from "@tanstack/react-query";

import { usePlaybackTimeline } from "../state/playback-timeline";
import type { VideoStatus } from "../types/video";

export function applyVideoEvent(client: QueryClient, type: string, payload: unknown) {
  if (!type.startsWith("video:")) return false;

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
    const status = payload as Partial<VideoStatus> | null;
    if (status && type === "video:state" && status.state && "currentVideo" in status)
      client.setQueryData<VideoStatus>(["/videos/player"], (old) =>
        old ? { ...old, ...status, receivedAt: Date.now() } : old,
      );
    else if (status && type === "video:viewers")
      client.setQueryData<VideoStatus>(["/videos/player"], (old) =>
        old ? { ...old, viewers: status.viewers ?? null } : old,
      );
    else refresh("/videos/player");
  } else if (type === "video:library:updated") {
    refresh("/videos");
    refresh("/videos/search");
  } else if (type === "video:queue") {
    refresh("/videos/queue");
  } else {
    refresh("/videos/player");
    refresh("/videos/queue");
    refresh("/videos/history");
    refresh("/history");
  }

  return true;
}
