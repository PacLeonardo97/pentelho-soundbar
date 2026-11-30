import type { QueryClient } from "@tanstack/react-query";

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
    if (progress && typeof progress.position === "number") {
      const position = progress.position;

      client.setQueryData<VideoStatus>(["/videos/player"], (old) =>
        old && old.currentVideo?.id === progress.videoId ? { ...old, position } : old,
      );
    }
  } else if (type === "video:state" || type === "video:viewers") {
    const status = payload as Partial<VideoStatus> | null;
    if (status && type === "video:state" && status.state && "currentVideo" in status)
      client.setQueryData<VideoStatus>(["/videos/player"], (old) =>
        old ? { ...old, ...status } : old,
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
  }

  return true;
}
