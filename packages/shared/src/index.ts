export type {
  ApiMethod,
  ApiPath,
  ApiRequestBody,
  ApiResponse,
  components as OpenApiComponents,
  paths as OpenApiPaths,
  Schema as OpenApiSchema,
} from "./generated/openapi-types";
export {
  ALL_WS_TOPICS,
  WS_PROTOCOL_VERSION,
  type WsClientCommand,
  type WsServerEnvelope,
  type WsTopic,
} from "./ws";
import type { Schema as OpenApiSchema } from "./generated/openapi-types";

export type BotStatus = { connected: boolean; channelId: string | null; error: string | null };
export type BotStatusResponse = OpenApiSchema<"BotStatusResponse">;
export type OverviewCounts = OpenApiSchema<"OverviewCounts">;
export type OverviewResponse = OpenApiSchema<"OverviewResponse">;
export type DatabaseMetricsSnapshot = OpenApiSchema<"DatabaseMetricsSnapshot">;
export type Sound = {
  id: number;
  name: string;
  original_filename: string;
  stored_filename: string;
  file_path: string;
  mime_type: string;
  size_bytes: number;
  duration_ms: number;
  volume: number;
  created_at: string;
  updated_at: string;
};
export type Command = OpenApiSchema<"Command">;
export type WsEvent = { type: string; payload: unknown; at: string };

export type PaginationMeta = OpenApiSchema<"PaginationMeta">;
export type PaginatedResponse<T> = { data: T[]; meta: PaginationMeta };

export type VideoProvider = "local" | "youtube" | "torrent";
export type VideoPlaybackState =
  "IDLE" | "RESOLVING" | "BUFFERING" | "CONNECTING" | "PLAYING" | "PAUSED" | "STOPPING" | "ERROR";
export type TorrentMetadataStatus = "verified" | "declared";
export type TorrentSwarmState =
  | "resolving_metadata"
  | "searching_peers"
  | "connecting"
  | "buffering"
  | "connected"
  | "recovering"
  | "temporarily_unavailable"
  | "waiting_peers";
export interface TorrentFileItem {
  index: number;
  name: string;
  path: string;
  sizeBytes: number;
}
export interface TorrentMetadata {
  resolutionId: string;
  infoHash: string;
  name: string;
  totalBytes: number;
  peers: number;
  files: PaginatedResponse<TorrentFileItem>;
  metadataStatus?: TorrentMetadataStatus;
  declaredOnly?: boolean;
  notice?: string;
}
export interface TorrentMetrics {
  peers: number;
  downloadBytesPerSecond: number;
  receivedBytes: number;
  bufferBytes: number;
  bufferSeconds: number | null;
  temporaryBytes: number;
  cacheBytes: number;
  swarm: TorrentSwarmState | string;
}
export interface VideoItem {
  torrent?: {
    infoHash: string;
    fileIndex: number;
    fileName: string;
    metadataResolved?: boolean;
  };
  id: string;
  provider: VideoProvider;
  sourceUrl?: string;
  title: string;
  description: string;
  thumbnailUrl: string;
  duration: number;
  width: number;
  height: number;
  fps: number;
  sizeBytes: number;
  createdAt: string;
}
export interface VideoPlaybackStatus {
  state: VideoPlaybackState;
  currentVideo: VideoItem | null;
  target?: MediaTarget;
  position: number;
  duration: number | null;
  volume: number;
  volumesByTarget?: Record<MediaTarget, number>;
  viewers: number | null;
  resolution: string;
  fps: number;
  bitrateKbps: number;
  seekable: boolean;
  error?: string;
  available: boolean;
  repeat?: "off" | "one" | "all";
  torrent?: TorrentMetrics;
}

export type MediaTarget = "teamspeak" | "discord" | "web";
export type VideoMediaTarget = MediaTarget;
export type VideoQueueItem = { id: string; video: VideoItem; targetAdapter?: MediaTarget };
export type MediaQueueKind = "sound" | "music" | "video";
export interface UnifiedQueueItem {
  id: string;
  kind: MediaQueueKind;
  targetAdapter?: MediaTarget;
  title: string;
  provider?: VideoProvider | "soundboard" | "youtube_music" | "spotify";
  durationMs: number | null;
  sizeBytes?: number;
  requestedBy: string;
  requestedName?: string;
  source: "teamspeak" | "web" | "api" | "event";
  soundId?: number;
  musicId?: number;
  video?: VideoItem;
}
export type VideoHistoryItem = {
  id: string;
  video: VideoItem;
  playedAt: string;
  status: "playing" | "completed" | "stopped" | "error";
  requestedBy: string;
  targetAdapter?: MediaTarget;
  error?: string;
};

/** Unified execution history entry returned by `GET /api/history`. */
export interface ActivityHistoryEntry {
  entry_id?: number;
  id: string | number;
  category?: string;
  kind: string;
  action?: string;
  title: string;
  resource_id?: string | null;
  queue_item_id?: string | null;
  correlation_id?: string | null;
  requested_by: string;
  requested_name: string | null;
  source: string;
  target_adapter?: MediaTarget | string;
  channel_id?: string | null;
  provider?: string | null;
  status: string;
  played_at: string;
  created_at?: string;
  started_at?: string | null;
  completed_at?: string | null;
  updated_at?: string;
  error_message: string | null;
  metadata: Record<string, unknown>;
  artist: string | null;
  command_name: string | null;
  sound_id?: number | null;
  track_id?: number | null;
  sound_name?: string | null;
}
