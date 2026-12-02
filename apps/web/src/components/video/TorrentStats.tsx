import { useQuery } from "@tanstack/react-query";

import { videoApi } from "../../lib/video-api";
import { useTorrentMetrics } from "../../state/torrent-metrics";
import { videoSize } from "../../types/video";

function swarmLabel(swarm: string): string {
  switch (swarm) {
    case "resolving_metadata":
      return "Buscando metadados";
    case "searching_peers":
    case "waiting_peers":
      return "Buscando peers";
    case "connecting":
      return "Conectando ao swarm";
    case "buffering":
      return "Preenchendo buffer";
    case "recovering":
      return "Recuperando conexão";
    case "temporarily_unavailable":
      return "Temporariamente indisponível";
    default:
      return "Conectado ao swarm";
  }
}

export function TorrentStats({ videoId }: { videoId: string }) {
  const fetched = useQuery({
    queryKey: ["/videos/player"],
    queryFn: ({ signal }) => videoApi.player(signal),
    select: (value) => (value.currentVideo?.id === videoId ? value.torrent : undefined),
    staleTime: 15000,
  }).data;
  const live = useTorrentMetrics((state) => (state.videoId === videoId ? state.metrics : null));
  const value = live ?? fetched;
  if (!value) return null;

  return (
    <div
      className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-slate-400 tabular-nums"
      aria-label="Conexão torrent"
    >
      <span>{value.peers} peers</span>
      <span>{videoSize(value.downloadBytesPerSecond)}/s</span>
      <span>Recebido: {videoSize(value.receivedBytes)}</span>
      <span>Buffer: {videoSize(value.bufferBytes)}</span>
      <span>Cache: {videoSize(value.cacheBytes)}</span>
      <span>Temporário: {videoSize(value.temporaryBytes)}</span>
      <span>{swarmLabel(value.swarm)}</span>
    </div>
  );
}
