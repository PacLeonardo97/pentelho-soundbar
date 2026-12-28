import {
  AlertCircle,
  AudioLines,
  GripHorizontal,
  ListVideo,
  LoaderCircle,
  Maximize,
  Maximize2,
  Minimize,
  Minimize2,
  Music2,
  Pause,
  PictureInPicture2,
  Play,
  Scaling,
  VideoOff,
  X,
} from "lucide-react";
import type { PointerEvent as ReactPointerEvent, RefObject } from "react";

import type { FloatingSize } from "../../features/now-playing/preferences";
import type { OverlayInfo } from "../../features/now-playing/status";
import type { LocalPlaybackState } from "../../features/now-playing/useNowPlayingPlayback";
import { cx } from "../../lib/class-names";
import { mediaTargetLabel } from "../../lib/media-target";
import { formatMediaTime, type NowPlayingSnapshot } from "../../types/nowPlaying";
import { StatusBadge, type StatusBadgeTone } from "../StatusBadge";
import { Button } from "../ui";
import { FloatingVolumeControl } from "./FloatingVolumeControl";

const sizeLabels: Record<FloatingSize, string> = {
  compact: "Compacto",
  medium: "Médio",
  large: "Grande",
};

const stateMeta: Record<string, { label: string; tone: StatusBadgeTone }> = {
  playing: { label: "Reproduzindo", tone: "success" },
  paused: { label: "Pausado", tone: "warning" },
  buffering: { label: "Carregando", tone: "info" },
  connecting: { label: "Conectando", tone: "info" },
  reconnecting: { label: "Reconectando", tone: "warning" },
  error: { label: "Erro", tone: "danger" },
  idle: { label: "Parado", tone: "neutral" },
};

export function FloatingPlayerChrome({
  state,
  target,
  size,
  minimized,
  canResize,
  onPointerDown,
  onPointerMove,
  onPointerEnd,
  onCycleSize,
  onToggleMinimized,
  onClose,
}: {
  state: string;
  target?: string | null;
  size: FloatingSize;
  minimized: boolean;
  canResize: boolean;
  onPointerDown: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onPointerMove: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onPointerEnd: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onCycleSize: () => void;
  onToggleMinimized: () => void;
  onClose: () => void;
}) {
  const badge = stateMeta[state] ?? { label: state, tone: "neutral" as const };

  return (
    <div
      data-testid="floating-player-drag-handle"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      className="flex cursor-grab touch-none items-center justify-between gap-2 rounded-t-2xl border-b border-[#293244] bg-[#141d2e] px-3 py-2 select-none active:cursor-grabbing"
    >
      <div className="flex min-w-0 items-center gap-2">
        <GripHorizontal size={15} className="shrink-0 text-slate-500" aria-hidden="true" />
        <StatusBadge tone={badge.tone} pulse={state === "playing"}>
          {badge.label}
        </StatusBadge>
        {target && (
          <span
            data-testid="floating-player-target"
            className="truncate rounded-full border border-indigo-400/30 bg-indigo-500/15 px-2 py-0.5 text-[11px] font-medium text-indigo-200"
          >
            {mediaTargetLabel(target)}
          </span>
        )}
      </div>

      <div className="flex shrink-0 items-center gap-0.5">
        {canResize && (
          <Button
            type="button"
            variant="subtle"
            icon
            className="size-7 border-transparent"
            aria-label={`Redimensionar player (${sizeLabels[size]})`}
            title={`Tamanho: ${sizeLabels[size]}`}
            onClick={onCycleSize}
          >
            <Scaling size={14} />
          </Button>
        )}
        <Button
          type="button"
          variant="subtle"
          icon
          className="size-7 border-transparent"
          aria-label={minimized ? "Expandir player" : "Minimizar player"}
          title={minimized ? "Expandir" : "Minimizar"}
          onClick={onToggleMinimized}
        >
          {minimized ? <Maximize2 size={14} /> : <Minimize2 size={14} />}
        </Button>
        <Button
          type="button"
          variant="subtle"
          icon
          className="size-7 border-transparent hover:text-red-300"
          aria-label="Fechar player local"
          title="Fechar reprodução local"
          onClick={onClose}
        >
          <X size={15} />
        </Button>
      </div>
    </div>
  );
}

export function FloatingMediaStage({
  isVideo,
  title,
  minimized,
  isFullscreen,
  overlay,
  audioRef,
  videoRef,
  videoStageRef,
  onToggleFullscreen,
}: {
  isVideo: boolean;
  title: string | null;
  minimized: boolean;
  isFullscreen: boolean;
  overlay: OverlayInfo | null;
  audioRef: RefObject<HTMLAudioElement | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  videoStageRef: RefObject<HTMLDivElement | null>;
  onToggleFullscreen: () => void;
}) {
  if (!isVideo) {
    return (
      <audio ref={audioRef} preload="none" aria-label={`Áudio de ${title ?? "mídia atual"}`}>
        <track kind="captions" />
      </audio>
    );
  }

  return (
    <div
      ref={videoStageRef}
      data-testid="floating-video-stage"
      className={cx(
        "relative bg-[#0b111d]",
        minimized ? "sr-only" : "aspect-video w-full overflow-hidden",
      )}
    >
      <video
        ref={videoRef}
        className="h-full w-full object-contain"
        autoPlay
        playsInline
        preload="none"
        aria-label={`Transmissão de ${title ?? "vídeo atual"}`}
      >
        <track kind="captions" />
      </video>
      {!minimized && overlay && (
        <div
          className="pointer-events-none absolute inset-0 grid place-items-center bg-[#0b111d]/85 px-4 text-center text-slate-300"
          role="status"
        >
          <span className="flex items-center gap-2 text-xs sm:text-sm">
            {overlay.kind === "loading" ? (
              <LoaderCircle size={18} className="motion-safe:animate-spin" aria-hidden="true" />
            ) : overlay.kind === "error" ? (
              <AlertCircle size={18} className="text-amber-400" aria-hidden="true" />
            ) : (
              <VideoOff size={18} aria-hidden="true" />
            )}
            {overlay.label}
          </span>
        </div>
      )}
      {isFullscreen && (
        <Button
          type="button"
          variant="subtle"
          icon
          className="absolute right-4 bottom-4 z-10 size-9 border-slate-500/60 bg-[#0b111d]/80 text-slate-100 backdrop-blur-sm hover:bg-[#141d2e]"
          aria-label="Sair da tela cheia (vídeo)"
          title="Sair da tela cheia"
          onClick={onToggleFullscreen}
        >
          <Minimize size={16} />
        </Button>
      )}
    </div>
  );
}

export function FloatingMiniBody({
  isSound,
  title,
  canListen,
  listening,
  playbackState,
  overlayLabel,
  volume,
  muted,
  onToggleListening,
  onToggleMute,
  onVolumeChange,
}: {
  isSound: boolean;
  title: string | null;
  canListen: boolean;
  listening: boolean;
  playbackState: LocalPlaybackState;
  overlayLabel: string | null;
  volume: number;
  muted: boolean;
  onToggleListening: () => void;
  onToggleMute: () => void;
  onVolumeChange: (value: number) => void;
}) {
  const displayTitle = title ?? "Mídia ativa";
  const subtitle = listening
    ? playbackState === "playing"
      ? "Ouvindo localmente"
      : (overlayLabel ?? "Conectando…")
    : "Escuta local pausada";

  return (
    <div className="flex min-w-0 items-center gap-2 px-3 py-2.5">
      <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-blue-500/15 text-blue-300">
        {isSound ? (
          <AudioLines size={16} aria-hidden="true" />
        ) : (
          <Music2 size={16} aria-hidden="true" />
        )}
      </span>
      <div className="min-w-0 flex-1 overflow-hidden">
        <p
          data-testid="floating-player-title"
          title={displayTitle}
          className="block w-full overflow-hidden text-sm font-semibold text-ellipsis whitespace-nowrap text-slate-100"
        >
          {displayTitle}
        </p>
        <p
          title={subtitle}
          className="block w-full overflow-hidden text-xs text-ellipsis whitespace-nowrap text-slate-400"
        >
          {subtitle}
        </p>
      </div>
      <Button
        type="button"
        variant={listening ? "secondary" : "primary"}
        icon
        className="size-8 shrink-0"
        disabled={!canListen}
        aria-label={listening ? "Parar" : "Assistir"}
        aria-pressed={listening}
        onClick={onToggleListening}
      >
        {listening ? <Pause size={15} /> : <Play size={15} />}
      </Button>
      <FloatingVolumeControl
        listening={listening}
        volume={volume}
        muted={muted}
        onToggleMute={onToggleMute}
        onVolumeChange={onVolumeChange}
      />
    </div>
  );
}

function FloatingProgress({
  positionMs,
  durationMs,
}: {
  positionMs: number | null;
  durationMs: number | null;
}) {
  if (positionMs === null && durationMs === null) return null;

  const pct =
    positionMs !== null && durationMs !== null && durationMs > 0
      ? Math.min(100, Math.max(0, (positionMs / durationMs) * 100))
      : 0;

  return (
    <div className="grid min-w-0 gap-1">
      <div
        role="progressbar"
        aria-label="Tempo decorrido"
        aria-valuemin={0}
        aria-valuemax={durationMs ?? 0}
        aria-valuenow={positionMs ?? 0}
        className="h-1.5 overflow-hidden rounded-full bg-slate-700"
      >
        <div
          className="h-full rounded-full bg-blue-500 transition-[width] duration-300 motion-reduce:transition-none"
          style={{ width: `${pct}%` }}
        />
      </div>
      <div className="flex justify-between text-[11px] text-slate-400 tabular-nums">
        <span>{formatMediaTime(positionMs)}</span>
        <span>{formatMediaTime(durationMs)}</span>
      </div>
    </div>
  );
}

function FloatingControlsBar({
  isVideo,
  canListen,
  listening,
  volume,
  muted,
  isFullscreen,
  canNativePip,
  queuesOpen,
  onToggleListening,
  onToggleMute,
  onVolumeChange,
  onToggleFullscreen,
  onNativePip,
  onToggleQueues,
}: {
  isVideo: boolean;
  canListen: boolean;
  listening: boolean;
  volume: number;
  muted: boolean;
  isFullscreen: boolean;
  canNativePip: boolean;
  queuesOpen: boolean;
  onToggleListening: () => void;
  onToggleMute: () => void;
  onVolumeChange: (value: number) => void;
  onToggleFullscreen: () => void;
  onNativePip: () => void;
  onToggleQueues: () => void;
}) {
  return (
    <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
      <div className="flex items-center gap-1.5">
        <Button
          type="button"
          variant={listening ? "secondary" : "primary"}
          className="h-8 px-3 text-xs"
          disabled={!canListen}
          aria-pressed={listening}
          onClick={onToggleListening}
        >
          {listening ? <Pause size={14} /> : <Play size={14} />}
          {listening ? "Parar" : "Assistir"}
        </Button>

        <Button
          type="button"
          variant={queuesOpen ? "secondary" : "subtle"}
          className="h-8 px-2.5 text-xs"
          aria-expanded={queuesOpen}
          onClick={onToggleQueues}
        >
          <ListVideo size={14} aria-hidden="true" />
          Filas de reprodução
        </Button>
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
        <FloatingVolumeControl
          sliderId="floating-player-volume"
          listening={listening}
          volume={volume}
          muted={muted}
          onToggleMute={onToggleMute}
          onVolumeChange={onVolumeChange}
        />

        {isVideo && canNativePip && (
          <Button
            type="button"
            variant="subtle"
            icon
            className="size-8 shrink-0"
            aria-label="Picture-in-Picture nativo"
            title="Picture-in-Picture do navegador"
            onClick={onNativePip}
          >
            <PictureInPicture2 size={16} />
          </Button>
        )}

        {isVideo && (
          <Button
            type="button"
            variant="subtle"
            icon
            className="size-8 shrink-0"
            aria-label={isFullscreen ? "Sair da tela cheia" : "Tela cheia"}
            aria-pressed={isFullscreen}
            title={isFullscreen ? "Sair da tela cheia" : "Tela cheia"}
            onClick={onToggleFullscreen}
          >
            {isFullscreen ? <Minimize size={16} /> : <Maximize size={16} />}
          </Button>
        )}
      </div>
    </div>
  );
}

function FloatingStatusBanner({
  overlay,
  playbackState,
  listening,
  onRetry,
}: {
  overlay: OverlayInfo;
  playbackState: LocalPlaybackState;
  listening: boolean;
  onRetry: () => void;
}) {
  const showRetry = (playbackState === "blocked" || playbackState === "error") && listening;

  return (
    <div
      className="flex min-w-0 items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-950/30 px-2.5 py-1.5 text-xs text-amber-200"
      role="status"
    >
      <span className="min-w-0 truncate">{overlay.label}</span>
      {showRetry && (
        <Button
          type="button"
          variant="secondary"
          className="h-6 shrink-0 px-2 text-xs"
          onClick={onRetry}
        >
          {playbackState === "blocked" ? "Continuar" : "Reconectar"}
        </Button>
      )}
    </div>
  );
}

export function FloatingExpandedBody({
  snapshot,
  isVideo,
  isSound,
  canListen,
  listening,
  playbackState,
  overlay,
  volume,
  muted,
  isFullscreen,
  canNativePip,
  queuesOpen,
  onToggleListening,
  onToggleMute,
  onVolumeChange,
  onRetry,
  onToggleFullscreen,
  onNativePip,
  onToggleQueues,
}: {
  snapshot: NowPlayingSnapshot;
  isVideo: boolean;
  isSound: boolean;
  canListen: boolean;
  listening: boolean;
  playbackState: LocalPlaybackState;
  overlay: OverlayInfo | null;
  volume: number;
  muted: boolean;
  isFullscreen: boolean;
  canNativePip: boolean;
  queuesOpen: boolean;
  onToggleListening: () => void;
  onToggleMute: () => void;
  onVolumeChange: (value: number) => void;
  onRetry: () => void;
  onToggleFullscreen: () => void;
  onNativePip: () => void;
  onToggleQueues: () => void;
}) {
  const showBanner = Boolean(overlay && (overlay.kind === "error" || (!isVideo && listening)));
  const displayTitle = snapshot.title ?? "Título indisponível";
  const sourceLabel = isSound ? "Som" : (snapshot.source ?? "Mídia do bot");
  const requesterSuffix = snapshot.requestedBy ? ` · ${snapshot.requestedBy}` : "";
  const metaLine = `${sourceLabel}${requesterSuffix}`;

  return (
    <div className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-3 p-3">
      <div className="flex min-w-0 items-start gap-3">
        {!isVideo && (
          <span className="grid size-11 shrink-0 place-items-center rounded-xl border border-blue-400/25 bg-blue-500/10 text-blue-300">
            {isSound ? (
              <AudioLines size={22} aria-hidden="true" />
            ) : (
              <Music2 size={22} aria-hidden="true" />
            )}
          </span>
        )}
        <div className="min-w-0 flex-1 overflow-hidden">
          <p
            data-testid="floating-player-title"
            title={displayTitle}
            className="block w-full overflow-hidden text-sm font-semibold text-ellipsis whitespace-nowrap text-slate-50"
          >
            {displayTitle}
          </p>
          {snapshot.artist && (
            <p
              title={snapshot.artist}
              className="block w-full overflow-hidden text-xs text-ellipsis whitespace-nowrap text-slate-300"
            >
              {snapshot.artist}
            </p>
          )}
          <p
            title={metaLine}
            className="block w-full overflow-hidden text-xs text-ellipsis whitespace-nowrap text-slate-400"
          >
            {metaLine}
          </p>
        </div>
      </div>

      {!isSound && (
        <FloatingProgress positionMs={snapshot.positionMs} durationMs={snapshot.durationMs} />
      )}

      <FloatingControlsBar
        isVideo={isVideo}
        canListen={canListen}
        listening={listening}
        volume={volume}
        muted={muted}
        isFullscreen={isFullscreen}
        canNativePip={canNativePip}
        queuesOpen={queuesOpen}
        onToggleListening={onToggleListening}
        onToggleMute={onToggleMute}
        onVolumeChange={onVolumeChange}
        onToggleFullscreen={onToggleFullscreen}
        onNativePip={onNativePip}
        onToggleQueues={onToggleQueues}
      />

      {showBanner && overlay && (
        <FloatingStatusBanner
          overlay={overlay}
          playbackState={playbackState}
          listening={listening}
          onRetry={onRetry}
        />
      )}

      {snapshot.state === "error" && snapshot.error && (
        <div
          className="rounded-lg border border-red-500/30 bg-red-950/30 px-2.5 py-1.5 text-xs text-red-200"
          role="alert"
        >
          {snapshot.error}
        </div>
      )}
    </div>
  );
}
