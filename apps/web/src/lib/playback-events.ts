import type { QueryClient } from "@tanstack/react-query";

import { usePlaybackTimeline } from "../state/playback-timeline";
import { applyVideoEvent } from "./video-events";
type EventMessage = { type: string; payload: unknown };
export function applyPlaybackMessage(queryClient: QueryClient, raw: string) {
  let message: EventMessage;
  try {
    message = JSON.parse(raw) as EventMessage;
  } catch {
    return;
  }

  if (!isEvent(message)) return;

  const { type, payload } = message;
  if (type === "history.updated") {
    void queryClient.invalidateQueries({ queryKey: ["/history"] });

    return;
  }

  if (applyVideoEvent(queryClient, type, payload)) return;
  if (type === "playback.progress") {
    applyMusicProgress(payload);

    return;
  }

  if (type === "playback.music_volume.changed") {
    queryClient.setQueryData<{ musicVolume: number }>(["/playback/status"], (old) =>
      old ? { ...old, musicVolume: Number(payload) } : old,
    );

    return;
  }

  if (type === "auto_channel.status") {
    queryClient.setQueryData(["/auto-channel/status"], payload);

    return;
  }

  const refresh = (key: string) => void queryClient.invalidateQueries({ queryKey: [key] });
  if (type === "playback.queue.updated") {
    refresh("/playback/queue");
    refresh("/history");

    return;
  }

  if (type.startsWith("playback.")) {
    refresh("/playback/status");
    if (type === "playback.finished" || type === "playback.error" || type === "playback.started") {
      refresh("/history");
      refresh("/music/history");
    }

    return;
  }

  if (type.startsWith("auto_channel.")) {
    refresh("/auto-channel/status");
    refresh("/bot/status");

    return;
  }

  if (type.startsWith("bot.")) {
    refresh("/bot/status");

    return;
  }

  if (type === "teamspeak.channels.updated") {
    refresh("/teamspeak/channels");
    refresh("/teamspeak/users");

    return;
  }

  if (type.startsWith("sound.")) {
    refresh("/sounds");

    return;
  }

  if (type.startsWith("command.")) {
    refresh("/commands");

    return;
  }

  if (type.startsWith("music.playlist.")) {
    refresh("/music/playlists");

    return;
  }

  if (type === "music.favorites.updated") refresh("/music/favorites");
}

function applyMusicProgress(payload: unknown) {
  const progress = payload as { id: string; progressMs: number };
  if (progress && typeof progress.id === "string" && Number.isFinite(progress.progressMs))
    usePlaybackTimeline.getState().musicTick(progress.id, progress.progressMs);
}

function isEvent(message: unknown): message is EventMessage {
  return Boolean(
    message && typeof message === "object" && "type" in message && typeof message.type === "string",
  );
}
