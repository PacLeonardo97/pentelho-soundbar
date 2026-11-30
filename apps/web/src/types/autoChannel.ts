/** Contrato esperado do backend para o gerenciamento automático de canais. */
export type AutoChannelState =
  | "DISABLED"
  | "CONNECTED"
  | "WAITING_IDLE_TIMEOUT"
  | "MOVING_CHANNEL"
  | "DISCONNECTING"
  | "WAITING_FOR_USERS"
  | "WAITING_JOIN_DELAY"
  | "CONNECTING"
  | "MANUALLY_DISCONNECTED"
  | "ERROR";

/** GET/PATCH /auto-channel/settings */
export type AutoChannelSettings = {
  enabled: boolean;
  idleTimeoutSeconds: number;
  joinDelaySeconds: number;
  pollIntervalSeconds: number;
  disconnectWhenEmpty: boolean;
  selectionStrategy: "most_users" | "first_available";
  ignoredChannels: string[];
  ignoredUids: string[];
  resumePlaybackOnReconnect: boolean;
};

/** GET /auto-channel/status — também enviado pelo WebSocket como `auto_channel.status`. Prazos em ISO. */
export type AutoChannelStatus = {
  enabled: boolean;
  state: AutoChannelState;
  channelId: string | null;
  channelName: string | null;
  channelUsers: number;
  serverUsers: number;
  channelChangeAt: string | null;
  disconnectAt: string | null;
  reconnectAt: string | null;
  nextTarget: string | null;
  lastReason: string | null;
};

export const stateLabels: Record<AutoChannelState, string> = {
  DISABLED: "Desativado",
  CONNECTED: "Conectado",
  WAITING_IDLE_TIMEOUT: "Canal vazio, aguardando",
  MOVING_CHANNEL: "Mudando de canal",
  DISCONNECTING: "Desconectando",
  WAITING_FOR_USERS: "Aguardando usuários",
  WAITING_JOIN_DELAY: "Aguardando para reconectar",
  CONNECTING: "Conectando",
  MANUALLY_DISCONNECTED: "Desconectado manualmente",
  ERROR: "Erro",
};

/** Segundos restantes até `deadline` (ISO), ou null. */
export function secondsLeft(deadline: string | null, nowMs = Date.now()) {
  if (!deadline) return null;

  return Math.max(0, Math.ceil((new Date(deadline).getTime() - nowMs) / 1000));
}

export function formatCountdown(s: number | null) {
  if (s === null) return "—";

  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}
