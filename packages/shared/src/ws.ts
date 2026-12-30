export const WS_PROTOCOL_VERSION = 1 as const;

export type WsTopic =
  | "playback"
  | "queue"
  | "history"
  | "bot"
  | "discord"
  | "video"
  | "voice"
  | "diagnostics"
  | "settings"
  | "system";

export const ALL_WS_TOPICS: readonly WsTopic[] = [
  "playback",
  "queue",
  "history",
  "bot",
  "discord",
  "video",
  "voice",
  "diagnostics",
  "settings",
  "system",
] as const;

export interface WsServerEnvelope<T = unknown> {
  v?: number;
  seq?: number;
  epoch?: string;
  topic?: WsTopic;
  type: string;
  payload: T;
  at: string;
}

export type WsClientCommand =
  | { op: "subscribe"; topics: WsTopic[] }
  | { op: "unsubscribe"; topics: WsTopic[] }
  | {
      op: "resync";
      topic?: WsTopic;
      lastSeq?: number;
      topicSeqs?: Partial<Record<WsTopic, number>>;
      epoch?: string;
    }
  | { op: "ping" };
