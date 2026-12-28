import { Activity, ChevronDown, ChevronUp } from "lucide-react";

import { mediaTargetLabel } from "../../lib/media-target";
import type { PlayerQualityMetrics } from "../../lib/webm-mse-player";
import type { NowPlayingVideoDiagnostics } from "../../types/nowPlaying";

interface VideoDiagnosticsPanelProps {
  open: boolean;
  onToggle: () => void;
  server: NowPlayingVideoDiagnostics | null;
  player: PlayerQualityMetrics | null;
  loading?: boolean;
  className?: string;
}

const UNAVAILABLE = "Indisponível";

function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return UNAVAILABLE;
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;

  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function formatNumber(value: number | null | undefined, suffix = ""): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return UNAVAILABLE;

  return `${value}${suffix}`;
}

function formatTransport(kind: string | null | undefined): string {
  if (!kind) return UNAVAILABLE;

  switch (kind) {
    case "http_webm":
      return "HTTP WebM (MSE)";
    case "web_rtc":
      return "WebRTC";
    case "http_ogg_opus":
      return "HTTP Ogg/Opus";
    default:
      return kind;
  }
}

function formatCodecs(server: NowPlayingVideoDiagnostics | null): string {
  const parts = [server?.videoCodec?.toUpperCase(), server?.audioCodec?.toUpperCase()].filter(
    Boolean,
  );

  return parts.length > 0 ? parts.join(" + ") : UNAVAILABLE;
}

function MetricRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-2 py-0.5 text-[11px]">
      <span className="text-slate-400">{label}</span>
      <span className="truncate font-mono text-slate-200 tabular-nums" title={value}>
        {value}
      </span>
    </div>
  );
}

function ServerMetricsSection({
  server,
  loading,
}: {
  server: NowPlayingVideoDiagnostics | null;
  loading: boolean;
}) {
  const webm = server?.webm;

  return (
    <section aria-label="Métricas do servidor">
      <h4 className="mb-1 text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
        Servidor {loading ? "(atualizando…)" : ""}
      </h4>
      <MetricRow
        label="Destino"
        value={server?.target ? mediaTargetLabel(server.target) : UNAVAILABLE}
      />
      <MetricRow label="Transporte" value={formatTransport(server?.transport)} />
      <MetricRow label="Codecs" value={formatCodecs(server)} />
      <MetricRow label="Resolução" value={server?.resolution ?? UNAVAILABLE} />
      <MetricRow label="FPS alvo" value={formatNumber(server?.fps, " fps")} />
      <MetricRow label="Bitrate" value={formatNumber(server?.bitrateKbps, " kbps")} />
      <MetricRow label="Espectadores" value={formatNumber(server?.viewers)} />
      {webm && (
        <>
          <MetricRow
            label="Frames muxados (V/K/A)"
            value={`${webm.videoFrames} / ${webm.videoKeyframes} / ${webm.audioFrames}`}
          />
          <MetricRow label="Desvio A/V" value={formatNumber(webm.avSkewMs, " ms")} />
          <MetricRow label="Dados muxados" value={formatBytes(webm.bytesMuxed)} />
        </>
      )}
    </section>
  );
}

function PlayerMetricsSection({ player }: { player: PlayerQualityMetrics | null }) {
  return (
    <section aria-label="Métricas do player">
      <h4 className="mb-1 text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
        Player (navegador)
      </h4>
      <MetricRow label="Resolução real" value={player?.resolution ?? UNAVAILABLE} />
      <MetricRow label="FPS efetivo" value={formatNumber(player?.effectiveFps, " fps")} />
      <MetricRow label="Frames decodificados" value={formatNumber(player?.decodedFrames)} />
      <MetricRow label="Frames descartados" value={formatNumber(player?.droppedFrames)} />
      <MetricRow label="Buffer local" value={formatNumber(player?.bufferSeconds, " s")} />
      <MetricRow label="Primeiro frame" value={formatNumber(player?.timeToFirstFrameMs, " ms")} />
      <MetricRow label="Travamentos (stalls)" value={formatNumber(player?.stalls)} />
      <MetricRow label="Reconexões" value={formatNumber(player?.reconnects)} />
      <MetricRow
        label="Recebido"
        value={player && player.bytesReceived > 0 ? formatBytes(player.bytesReceived) : UNAVAILABLE}
      />
      {player?.lastError && (
        <p
          role="alert"
          className="mt-1 rounded border border-rose-500/30 bg-rose-950/40 px-2 py-1 text-[11px] text-rose-200"
        >
          {player.lastError}
        </p>
      )}
    </section>
  );
}

export function VideoDiagnosticsPanel({
  open,
  onToggle,
  server,
  player,
  loading = false,
  className = "",
}: VideoDiagnosticsPanelProps) {
  return (
    <div
      data-testid="video-diagnostics-section"
      className={`border-t border-slate-800/80 ${className}`.trim()}
    >
      <button
        type="button"
        aria-expanded={open}
        aria-controls="video-diagnostics-body"
        onClick={onToggle}
        className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-xs font-medium text-slate-300 transition-colors hover:bg-slate-800/40 hover:text-slate-100"
      >
        <span className="inline-flex items-center gap-1.5">
          <Activity size={13} className="text-indigo-400" aria-hidden="true" />
          Diagnóstico da transmissão
        </span>
        {open ? (
          <ChevronUp size={14} aria-hidden="true" />
        ) : (
          <ChevronDown size={14} aria-hidden="true" />
        )}
      </button>

      {open && (
        <div
          id="video-diagnostics-body"
          data-testid="video-diagnostics-body"
          className="grid max-h-64 gap-3 overflow-y-auto border-t border-slate-800/60 bg-[#0b111d]/90 px-3 py-2.5"
        >
          <ServerMetricsSection server={server} loading={loading} />
          <PlayerMetricsSection player={player} />
        </div>
      )}
    </div>
  );
}
