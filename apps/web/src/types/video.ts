import type { MediaTarget, TorrentMetrics, VideoMediaTarget } from "@soundbot/shared";
export type VideoProvider = "local" | "youtube" | "torrent";
export type VideoSearchProvider = Exclude<VideoProvider, "torrent">;
export type VideoState =
  "idle" | "resolving" | "buffering" | "connecting" | "playing" | "paused" | "stopping" | "error";

export interface VideoItem {
  torrent?: { infoHash: string; fileIndex: number; fileName: string; metadataResolved?: boolean };
  id: string;
  provider: VideoProvider;
  title: string;
  description?: string;
  thumbnailUrl?: string;
  duration?: number;
  width?: number;
  height?: number;
  fps?: number;
  sizeBytes?: number;
  sourceUrl?: string;
  createdAt?: string;
  channel?: string;
  processingStatus?: "pending" | "processing" | "ready" | "error";
  thumbnailStatus?: "pending" | "processing" | "ready" | "error";
}

export interface VideoStatus {
  receivedAt?: number;
  torrent?: TorrentMetrics;
  state: VideoState;
  currentVideo: VideoItem | null;
  position: number;
  duration: number | null;
  volume: number;
  volumesByTarget?: Record<VideoMediaTarget, number>;
  viewers: number | null;
  resolution: string;
  fps: number;
  bitrateKbps: number;
  seekable: boolean;
  repeat: "off" | "one" | "all";
  error?: string;
  simulation?: boolean;
}

export interface VideoQueueItem {
  id: string;
  video: VideoItem;
  targetAdapter?: MediaTarget;
}

export interface VideoHistoryItem {
  id: string;
  video: VideoItem;
  playedAt: string;
  status: "playing" | "completed" | "stopped" | "error";
  requestedBy: string;
  targetAdapter?: MediaTarget;
  error?: string;
}

export interface VideoList<T> {
  data: T[];
  meta: {
    page: number;
    limit: number;
    total: number;
    totalPages: number;
    hasNextPage: boolean;
    hasPreviousPage: boolean;
  };
}

export type VideoRequest =
  { provider: "local" | "torrent"; videoId: string } | { provider: "youtube"; sourceUrl: string };

export function videoRequest(video: VideoItem): VideoRequest {
  if (video.provider === "local" || video.provider === "torrent")
    return { provider: video.provider, videoId: video.id };
  if (!video.sourceUrl) throw new Error("O vídeo não possui URL de origem.");

  return { provider: "youtube", sourceUrl: video.sourceUrl };
}

export const videoStates: Record<VideoState, string> = {
  idle: "Parado",
  resolving: "Resolvendo vídeo",
  buffering: "Carregando",
  connecting: "Conectando",
  playing: "Reproduzindo",
  paused: "Pausado",
  stopping: "Encerrando",
  error: "Erro na transmissão",
};

export function videoTime(value = 0) {
  const seconds = Math.max(0, Math.floor(value));
  const minutes = Math.floor(seconds / 60);

  return `${minutes}:${String(seconds % 60).padStart(2, "0")}`;
}

export function videoSize(value?: number) {
  if (value === undefined) return "Tamanho indisponível";

  const units = ["B", "KB", "MB", "GB"];
  let size = value;
  let unit = 0;

  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }

  return `${size.toLocaleString("pt-BR", { maximumFractionDigits: unit === 0 ? 0 : 1 })} ${units[unit]}`;
}

export function videoResolution(video: Pick<VideoItem, "width" | "height">) {
  return video.width && video.height ? `${video.width}×${video.height}` : "Resolução indisponível";
}

export function videoProvider(provider: VideoProvider) {
  return provider === "local" ? "Local" : provider === "torrent" ? "Torrent" : "YouTube";
}
