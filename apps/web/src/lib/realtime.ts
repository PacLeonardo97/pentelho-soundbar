import type { WsClientCommand, WsServerEnvelope, WsTopic } from "@soundbot/shared";
import type { QueryClient } from "@tanstack/react-query";

import { applyPlaybackMessage } from "./playback-events";
import { queryKeys } from "./query-keys";

const BASE_RECONNECT_DELAY_MS = 1_000;
const MAX_RECONNECT_DELAY_MS = 30_000;
const MAX_BUFFERED_PER_TOPIC = 64;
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

interface BufferedFrame {
  seq: number;
  raw: string;
}

interface TopicCursor {
  /** `null` = unknown (not yet initialized by server); `0` = explicitly initialized at zero. */
  seq: number | null;
  resyncing: boolean;
  buffered: BufferedFrame[];
}

interface StreamCursor {
  epoch: string | null;
  topics: Map<WsTopic, TopicCursor>;
}

function getTopicCursor(cursor: StreamCursor, topic: WsTopic): TopicCursor {
  let entry = cursor.topics.get(topic);
  if (!entry) {
    entry = { seq: null, resyncing: false, buffered: [] };
    cursor.topics.set(topic, entry);
  }

  return entry;
}

function applyTopicSeqMap(
  cursor: StreamCursor,
  topicSeqs: Record<string, number> | undefined,
  mode: "replace" | "init_only",
) {
  if (!topicSeqs) return;

  for (const [topic, seq] of Object.entries(topicSeqs)) {
    if (typeof seq !== "number" || seq < 0) continue;

    const entry = getTopicCursor(cursor, topic as WsTopic);
    if (mode === "init_only" && entry.seq !== null) continue;
    entry.seq = seq;
    if (mode === "replace") {
      entry.resyncing = false;
      entry.buffered = [];
    }
  }
}

function drainContiguousBuffer(client: QueryClient, entry: TopicCursor) {
  if (entry.seq === null) return;

  while (entry.buffered.length > 0 && entry.buffered[0].seq <= entry.seq) {
    entry.buffered.shift();
  }

  while (entry.buffered.length > 0 && entry.buffered[0].seq === entry.seq + 1) {
    const next = entry.buffered.shift();
    if (!next) break;
    entry.seq = next.seq;
    applyPlaybackMessage(client, next.raw);
  }
}

function bufferFutureFrame(entry: TopicCursor, seq: number, raw: string) {
  if (entry.buffered.some((item) => item.seq === seq)) return;
  entry.buffered.push({ seq, raw });
  entry.buffered.sort((a, b) => a.seq - b.seq);
  if (entry.buffered.length > MAX_BUFFERED_PER_TOPIC) {
    entry.buffered.splice(0, entry.buffered.length - MAX_BUFFERED_PER_TOPIC);
  }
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
  payload: { epoch?: string; topicSeqs?: Record<string, number> } | null,
  cursor: StreamCursor,
) {
  const incomingEpoch = payload?.epoch ?? parsed.epoch ?? null;
  const restarted =
    cursor.epoch !== null && incomingEpoch !== null && cursor.epoch !== incomingEpoch;
  if (incomingEpoch) cursor.epoch = incomingEpoch;
  if (restarted) {
    cursor.topics.clear();
  }

  applyTopicSeqMap(cursor, payload?.topicSeqs, restarted ? "replace" : "init_only");
  if (restarted) invalidateActiveExceptNowPlaying(client);
}

function handleSystemResyncComplete(
  client: QueryClient,
  payload: { topic?: WsTopic; seq?: number; epoch?: string; snapshotApplied?: boolean } | null,
  cursor: StreamCursor,
  sendCommand: (cmd: WsClientCommand) => void,
) {
  if (payload?.epoch) cursor.epoch = payload.epoch;
  if (!payload?.topic) return;

  const entry = getTopicCursor(cursor, payload.topic);
  entry.resyncing = false;
  if (payload.snapshotApplied) {
    if (typeof payload.seq === "number") entry.seq = payload.seq;
    entry.buffered = entry.buffered.filter((frame) => entry.seq === null || frame.seq > entry.seq);
    invalidateActiveExceptNowPlaying(client);
  }

  drainContiguousBuffer(client, entry);

  // If frames remain buffered after an incomplete replay, avoid trapping them forever:
  // trigger an authoritative snapshot fallback or flush and invalidate active queries.
  if (entry.buffered.length > 0) {
    if (!payload.snapshotApplied && cursor.epoch) {
      entry.resyncing = true;
      sendCommand({ op: "resync", epoch: cursor.epoch });
    } else {
      for (const frame of entry.buffered.splice(0)) {
        entry.seq = frame.seq;
        applyPlaybackMessage(client, frame.raw);
      }

      invalidateActiveExceptNowPlaying(client);
    }
  }
}

function handleSystemControl(
  client: QueryClient,
  parsed: WsServerEnvelope,
  cursor: StreamCursor,
  sendCommand: (cmd: WsClientCommand) => void,
): boolean {
  if (parsed.type === "system.pong") return true;

  const payload =
    parsed.payload && typeof parsed.payload === "object"
      ? (parsed.payload as {
          epoch?: string;
          topic?: WsTopic;
          seq?: number;
          snapshotApplied?: boolean;
          topicSeqs?: Record<string, number>;
          removedTopics?: WsTopic[];
        })
      : null;

  if (parsed.type === "system.subscribed") {
    if (Array.isArray(payload?.removedTopics)) {
      for (const removed of payload.removedTopics) {
        cursor.topics.delete(removed);
      }
    }

    applyTopicSeqMap(cursor, payload?.topicSeqs, "init_only");

    return true;
  }

  if (parsed.type === "system.ready") {
    handleSystemReady(client, parsed, payload, cursor);

    return true;
  }

  if (parsed.type === "system.resync_complete") {
    handleSystemResyncComplete(client, payload, cursor, sendCommand);

    return true;
  }

  if (parsed.type === "system.resync") {
    if (payload?.epoch) cursor.epoch = payload.epoch;
    applyTopicSeqMap(cursor, payload?.topicSeqs, "replace");
    invalidateActiveExceptNowPlaying(client);

    return true;
  }

  return false;
}

function handleSequencedEvent(
  client: QueryClient,
  parsed: WsServerEnvelope,
  raw: string,
  cursor: StreamCursor,
  sendCommand: (cmd: WsClientCommand) => void,
) {
  const seq = typeof parsed.seq === "number" ? parsed.seq : 0;
  const epoch = typeof parsed.epoch === "string" && parsed.epoch.length > 0 ? parsed.epoch : null;
  const topic = parsed.topic;

  // Ephemeral / unsequenced frames (e.g. coalesced progress ticks or legacy envelopes) apply directly.
  if (seq <= 0 || !epoch || !topic) {
    applyPlaybackMessage(client, raw);

    return;
  }

  if (cursor.epoch !== epoch) {
    const restarted = cursor.epoch !== null;
    cursor.epoch = epoch;
    cursor.topics.clear();

    const entry = getTopicCursor(cursor, topic);
    entry.seq = seq;
    applyPlaybackMessage(client, raw);
    if (restarted) invalidateActiveExceptNowPlaying(client);

    return;
  }

  const entry = getTopicCursor(cursor, topic);
  if (entry.seq === null) {
    // Unknown cursor (no prior system.ready/system.subscribed for this topic): accept initial seq.
    entry.seq = seq;
    applyPlaybackMessage(client, raw);
    drainContiguousBuffer(client, entry);

    return;
  }

  if (seq <= entry.seq) {
    // Duplicate or already-applied frame.
    return;
  }

  if (seq === entry.seq + 1) {
    entry.seq = seq;
    applyPlaybackMessage(client, raw);
    drainContiguousBuffer(client, entry);

    return;
  }

  // Real per-topic gap detected (including entry.seq === 0 receiving seq >= 2):
  // buffer future frame WITHOUT advancing cursor prematurely.
  bufferFutureFrame(entry, seq, raw);
  if (!entry.resyncing) {
    entry.resyncing = true;
    sendCommand({ op: "resync", topic, lastSeq: entry.seq, epoch });
  }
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
  const cursor: StreamCursor = { epoch: null, topics: new Map() };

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
      if (!parsed || handleSystemControl(client, parsed, cursor, sendCommand)) return;
      handleSequencedEvent(client, parsed, raw, cursor, sendCommand);
    };

    socket.onerror = () => {};

    socket.onopen = () => {
      attempt = 0;
      if (connectedOnce) {
        if (cursor.epoch && cursor.topics.size > 0) {
          const topicSeqs: Partial<Record<WsTopic, number>> = {};

          for (const [topic, state] of cursor.topics.entries()) {
            if (state.seq !== null) topicSeqs[topic] = state.seq;
            state.resyncing = false;
            state.buffered = [];
          }

          if (Object.keys(topicSeqs).length > 0) {
            sendCommand({ op: "resync", topicSeqs, epoch: cursor.epoch });
          }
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
