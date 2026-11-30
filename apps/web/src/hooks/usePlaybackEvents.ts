import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { DEBUG } from "../lib/api";
import { applyVideoEvent } from "../lib/video-events";
import { VIDEO_MOCK_EVENT } from "../mocks/videoMock";

type EventMessage = { type: string; payload: unknown };

export function usePlaybackEvents() {
  const queryClient = useQueryClient();

  useEffect(() => {
    let socket: WebSocket;
    try {
      socket = new WebSocket(
        `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws`,
      );
    } catch {
      return;
    }

    socket.onerror = () => {};

    socket.onmessage = (event) => {
      let message: EventMessage;
      try {
        message = JSON.parse(event.data) as EventMessage;
      } catch {
        return;
      }

      const { type, payload } = message;
      if (applyVideoEvent(queryClient, type, payload)) return;
      if (type === "playback.progress") {
        const progress = payload as { id: string; progressMs: number };
        queryClient.setQueryData<{ current?: { id: string }; progressMs: number }>(
          ["/playback/status"],
          (old) =>
            old?.current?.id === progress.id ? { ...old, progressMs: progress.progressMs } : old,
        );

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
        if (
          type === "playback.finished" ||
          type === "playback.error" ||
          type === "playback.started"
        ) {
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
    };

    return () => socket.close();
  }, [queryClient]);

  useEffect(() => {
    if (!DEBUG) return;

    const listener = (event: Event) => {
      const { type, payload } = (event as CustomEvent<EventMessage>).detail;
      applyVideoEvent(queryClient, type, payload);
    };

    window.addEventListener(VIDEO_MOCK_EVENT, listener);

    return () => window.removeEventListener(VIDEO_MOCK_EVENT, listener);
  }, [queryClient]);
}
