import type { QueryClient } from "@tanstack/react-query";

import { applyPlaybackMessage } from "./playback-events";
import { queryKeys } from "./query-keys";

const connections = new WeakMap<QueryClient, { users: number; close: () => void }>();
export function connectRealtime(client: QueryClient) {
  const current = connections.get(client);
  if (current) {
    current.users++;

    return () => {
      if (--current.users === 0) current.close();
    };
  }

  let socket: WebSocket | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let delay = 1000;
  let connectedOnce = false;
  const connection = {
    users: 1,
    close: () => {
      stopped = true;
      clearTimeout(timer);
      if (socket) {
        socket.onclose = null;
        socket.onmessage = null;
        socket.onerror = null;
        socket.onopen = null;
        socket.close();
      }

      connections.delete(client);
    },
  };
  const open = () => {
    if (stopped) return;
    try {
      socket = new WebSocket(
        `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws`,
      );
    } catch {
      schedule();

      return;
    }

    socket.onmessage = (event) => applyPlaybackMessage(client, String(event.data));
    socket.onerror = () => {};

    socket.onopen = () => {
      delay = 1000;
      if (connectedOnce)
        for (const query of client.getQueryCache().findAll({ type: "active" })) {
          // Now Playing is resynchronized authoritatively via the `now_playing.snapshot` WS event.
          if (query.queryKey[0] === queryKeys.nowPlaying[0]) continue;
          void client.invalidateQueries({ queryKey: query.queryKey, exact: true });
        }

      connectedOnce = true;
    };

    socket.onclose = schedule;
  };

  const schedule = () => {
    if (stopped) return;
    clearTimeout(timer);
    timer = setTimeout(open, delay);
    delay = Math.min(delay * 2, 30000);
  };

  connections.set(client, connection);
  timer = setTimeout(open, 0);

  return () => {
    if (--connection.users === 0) connection.close();
  };
}
