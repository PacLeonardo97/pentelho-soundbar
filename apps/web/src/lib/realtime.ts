import type { WsClientCommand, WsServerEnvelope, WsTopic } from "@soundbot/shared";
import type { QueryClient } from "@tanstack/react-query";

import { applyPlaybackMessage } from "./playback-events";
import { queryKeys } from "./query-keys";

const BASE_RECONNECT_DELAY_MS = 1_000;
const MAX_RECONNECT_DELAY_MS = 30_000;
const UNAUTHORIZED_CLOSE_CODES = new Set([1008, 4401]);

export function computeReconnectDelay(attempt: number, random: () => number = Math.random): number {
  const base = Math.min(
    BASE_RECONNECT_DELAY_MS * 2 ** Math.max(0, attempt),
    MAX_RECONNECT_DELAY_MS,
  );
  const jitterFactor = 0.75 + random() * 0.5;

  return Math.min(MAX_RECONNECT_DELAY_MS, Math.round(base * jitterFactor));
}

function invalidateActiveExceptNowPlaying(client: QueryClient) {
  for (const query of client.getQueryCache().findAll({ type: "active" })) {
    // Now Playing is resynchronized authoritatively via the `now_playing.snapshot` WS event.
    if (query.queryKey[0] === queryKeys.nowPlaying[0]) continue;
    void client.invalidateQueries({ queryKey: query.queryKey, exact: true });
  }
}

interface RealtimeConnection {
  users: number;
  close: () => void;
  send: (cmd: WsClientCommand) => void;
}

interface StreamCursor {
  epoch: string | null;
  seq: number;
}

function parseEnvelope(raw: string): WsServerEnvelope | null {
  try {
    const candidate = JSON.parse(raw) as unknown;
    if (candidate && typeof candidate === "object" && "type" in candidate) {
      const env = candidate as WsServerEnvelope;

      return typeof env.type === "string" ? env : null;
    }
  } catch {
    return null;
  }

  return null;
}

function handleSystemReady(
  client: QueryClient,
  parsed: WsServerEnvelope,
  payload: { epoch?: string; snapshotSeq?: number } | null,
  cursor: StreamCursor,
) {
  const incomingEpoch = payload?.epoch ?? parsed.epoch ?? null;
  const snapSeq =
    typeof payload?.snapshotSeq === "number" ? payload.snapshotSeq : (parsed.seq ?? 0);
  const restarted =
    cursor.epoch !== null && incomingEpoch !== null && cursor.epoch !== incomingEpoch;
  if (incomingEpoch) cursor.epoch = incomingEpoch;
  cursor.seq = Math.max(0, snapSeq);
  if (restarted) invalidateActiveExceptNowPlaying(client);
}

function handleSystemControl(
  client: QueryClient,
  parsed: WsServerEnvelope,
  cursor: StreamCursor,
): boolean {
  if (parsed.type === "system.subscribed" || parsed.type === "system.pong") {
    return true;
  }

  const payload =
    parsed.payload && typeof parsed.payload === "object"
      ? (parsed.payload as { epoch?: string; snapshotSeq?: number; seq?: number })
      : null;

  if (parsed.type === "system.ready") {
    handleSystemReady(client, parsed, payload, cursor);

    return true;
  }

  if (parsed.type === "system.resync") {
    if (payload?.epoch) cursor.epoch = payload.epoch;
    if (typeof payload?.seq === "number") cursor.seq = payload.seq;
    invalidateActiveExceptNowPlaying(client);

    return true;
  }

  return false;
}

function acceptSequencedFrame(
  parsed: WsServerEnvelope,
  cursor: StreamCursor,
  sendCommand: (cmd: WsClientCommand) => void,
): boolean {
  const seq = typeof parsed.seq === "number" ? parsed.seq : 0;
  const epoch = typeof parsed.epoch === "string" && parsed.epoch.length > 0 ? parsed.epoch : null;
  if (seq <= 0 || !epoch) return true;

  if (cursor.epoch !== epoch) {
    cursor.epoch = epoch;
    cursor.seq = seq;

    return true;
  }

  if (seq <= cursor.seq) return false;

  if (cursor.seq > 0 && seq > cursor.seq + 1) {
    sendCommand({ op: "resync", lastSeq: cursor.seq, epoch });
  }

  cursor.seq = seq;

  return true;
}

const connections = new WeakMap<QueryClient, RealtimeConnection>();

export function setRealtimeTopics(client: QueryClient, topics: WsTopic[]) {
  connections.get(client)?.send({ op: "subscribe", topics });
}

export function connectRealtime(client: QueryClient, options?: { random?: () => number }) {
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
  let attempt = 0;
  let connectedOnce = false;
  const cursor: StreamCursor = { epoch: null, seq: 0 };

  const sendCommand = (cmd: WsClientCommand) => {
    if (socket && socket.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify(cmd));
    }
  };

  const connection: RealtimeConnection = {
    users: 1,
    send: sendCommand,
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

    socket.onmessage = (event) => {
      const raw = String(event.data);
      const parsed = parseEnvelope(raw);
      if (!parsed || handleSystemControl(client, parsed, cursor)) return;
      if (!acceptSequencedFrame(parsed, cursor, sendCommand)) return;

      applyPlaybackMessage(client, raw);
    };

    socket.onerror = () => {};

    socket.onopen = () => {
      attempt = 0;
      if (connectedOnce) {
        if (cursor.seq > 0 && cursor.epoch) {
          sendCommand({ op: "resync", lastSeq: cursor.seq, epoch: cursor.epoch });
        }

        invalidateActiveExceptNowPlaying(client);
      }

      connectedOnce = true;
    };

    socket.onclose = (event) => {
      if (event && UNAUTHORIZED_CLOSE_CODES.has(event.code)) {
        stopped = true;
        clearTimeout(timer);

        return;
      }

      schedule();
    };
  };

  const schedule = () => {
    if (stopped) return;
    clearTimeout(timer);

    const delay = computeReconnectDelay(attempt, options?.random);
    attempt = Math.min(attempt + 1, 10);
    timer = setTimeout(open, delay);
  };

  connections.set(client, connection);
  timer = setTimeout(open, 0);

  return () => {
    if (--connection.users === 0) connection.close();
  };
}
