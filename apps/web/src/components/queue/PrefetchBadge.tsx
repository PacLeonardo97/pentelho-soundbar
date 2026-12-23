import { usePrefetchStatus } from "../../state/prefetch-status";
import { videoProvider, videoSize } from "../../types/video";

function swarmLabel(swarm: string): string {
  switch (swarm) {
    case "resolving_metadata":
      return "Buscando metadados";
    case "searching_peers":
    case "waiting_peers":
      return "Buscando fontes do arquivo";
    case "connecting":
      return "Conectando às fontes";
    case "buffering":
      return "Carregando parte do arquivo";
    case "recovering":
      return "Recuperando conexão";
    case "temporarily_unavailable":
      return "Temporariamente indisponível";
    default:
      return "Conectado às fontes";
  }
}

function statusLabel(status: string): string {
  switch (status) {
    case "ready":
      return "Pronto para tocar";
    case "buffering":
      return "Preparando próxima mídia";
    case "preparing":
      return "Preparando";
    case "error":
      return "Não foi possível preparar a próxima mídia";
    default:
      return "Preparando próxima mídia";
  }
}

function statusTone(status: string): string {
  if (status === "ready") return "bg-emerald-500/20 text-emerald-300";
  if (status === "error") return "bg-rose-500/20 text-rose-300";

  return "bg-amber-500/20 text-amber-300";
}

export function PrefetchBadge({ itemId }: { itemId: string }) {
  const prefetch = usePrefetchStatus((state) =>
    state.prefetch?.itemId === itemId ? state.prefetch : null,
  );
  if (!prefetch) return null;

  const torrent = prefetch.torrent;
  const pct =
    prefetch.targetBytes && prefetch.targetBytes > 0
      ? Math.min(100, Math.round((prefetch.bufferedBytes / prefetch.targetBytes) * 100))
      : null;

  return (
    <div
      className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-slate-400 tabular-nums"
      aria-label="Preparação da próxima mídia"
    >
      <span
        className={`rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide ${statusTone(prefetch.status)}`}
      >
        {statusLabel(prefetch.status)}
      </span>
      {torrent ? (
        <>
          <span>{torrent.peers} peers</span>
          <span>{videoSize(torrent.downloadBytesPerSecond)}/s</span>
          <span>Recebido: {videoSize(torrent.receivedBytes)}</span>
          <span>Buffer: {videoSize(torrent.bufferBytes)}</span>
          <span>Cache: {videoSize(torrent.cacheBytes)}</span>
          <span>Temporário: {videoSize(torrent.temporaryBytes)}</span>
          <span>{swarmLabel(torrent.swarm)}</span>
        </>
      ) : (
        <>
          <span>
            {prefetch.provider === "local" || prefetch.provider === "soundboard"
              ? `Cache local: ${videoSize(prefetch.bufferedBytes)}`
              : `Buffer: ${videoSize(prefetch.bufferedBytes)}${pct !== null ? ` (${pct}%)` : ""}`}
          </span>
          {prefetch.kind === "video" && (
            <span>
              Origem:{" "}
              {prefetch.provider === "youtube" || prefetch.provider === "local"
                ? videoProvider(prefetch.provider)
                : prefetch.provider}
            </span>
          )}
          {prefetch.resolution && <span>{prefetch.resolution}</span>}
          {prefetch.fps ? <span>{prefetch.fps} FPS</span> : null}
        </>
      )}
    </div>
  );
}
