import { AlertCircle, AudioLines, LoaderCircle, Music2, VideoOff } from "lucide-react";
import type { RefObject } from "react";

import type { LocalPlaybackState } from "../../features/now-playing/useNowPlayingPlayback";
import type { NowPlayingSnapshot } from "../../types/nowPlaying";

interface NowPlayingMediaProps {
  snapshot: NowPlayingSnapshot;
  audioRef: RefObject<HTMLAudioElement | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  listening: boolean;
  playbackState: LocalPlaybackState;
  playbackMessage: string | null;
}

interface VideoOverlay {
  kind: "loading" | "error" | "idle";
  label: string;
}

function resolveVideoOverlay(
  snapshot: NowPlayingSnapshot,
  listening: boolean,
  playbackState: LocalPlaybackState,
  playbackMessage: string | null,
): VideoOverlay | null {
  const transport = snapshot.transport;

  if (!transport) {
    if (snapshot.state === "connecting" || snapshot.state === "buffering") {
      return { kind: "loading", label: "Preparando transmissão de vídeo…" };
    }

    return { kind: "idle", label: "Transporte de vídeo indisponível" };
  }

  if (transport.kind === "unsupported") {
    return { kind: "error", label: "Transporte de vídeo não suportado neste navegador" };
  }

  if (!listening) {
    return {
      kind: "idle",
      label: "Reprodução local desativada por você",
    };
  }

  if (playbackState === "connecting" || playbackState === "buffering") {
    return { kind: "loading", label: playbackMessage ?? "Conectando à transmissão de vídeo…" };
  }

  if (playbackState === "blocked") {
    return {
      kind: "error",
      label: playbackMessage ?? "Reprodução automática bloqueada. Clique em continuar.",
    };
  }

  if (playbackState === "error") {
    return { kind: "error", label: playbackMessage ?? "Erro na reprodução local do vídeo." };
  }

  return null;
}

export function NowPlayingMedia({
  snapshot,
  audioRef,
  videoRef,
  listening,
  playbackState,
  playbackMessage,
}: NowPlayingMediaProps) {
  const video = snapshot.hasVideo || snapshot.transport?.kind === "web_rtc";

  if (video) {
    const overlay = resolveVideoOverlay(snapshot, listening, playbackState, playbackMessage);

    return (
      <div className="relative overflow-hidden rounded-xl border border-[#344763] bg-[#0b111d]">
        <video
          ref={videoRef}
          className="aspect-video h-full w-full object-contain"
          playsInline
          preload="none"
          aria-label={`Transmissão de ${snapshot.title ?? "vídeo atual"}`}
        >
          <track kind="captions" />
        </video>
        {overlay && (
          <div
            className="pointer-events-none absolute inset-0 grid place-items-center bg-[#0b111d]/85 px-4 text-center text-slate-300"
            role="status"
          >
            <span className="flex items-center gap-2 text-sm">
              {overlay.kind === "loading" ? (
                <LoaderCircle size={20} className="motion-safe:animate-spin" aria-hidden="true" />
              ) : overlay.kind === "error" ? (
                <AlertCircle size={20} className="text-amber-400" aria-hidden="true" />
              ) : (
                <VideoOff size={20} aria-hidden="true" />
              )}
              {overlay.label}
            </span>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="grid aspect-video place-items-center overflow-hidden rounded-xl border border-[#344763] bg-[radial-gradient(circle_at_center,#263b60_0%,#111a29_70%)]">
      <audio
        ref={audioRef}
        preload="none"
        aria-label={`Áudio de ${snapshot.title ?? "mídia atual"}`}
      >
        <track kind="captions" />
      </audio>
      <div className="grid place-items-center gap-3 text-blue-300">
        <span className="grid size-20 place-items-center rounded-full border border-blue-400/30 bg-blue-500/10">
          {snapshot.mediaType === "sound" ? (
            <AudioLines size={36} aria-hidden="true" />
          ) : (
            <Music2 size={36} aria-hidden="true" />
          )}
        </span>
        <span className="text-xs font-semibold tracking-[0.16em] text-slate-400">
          {listening ? "ESCUTA LOCAL" : "ÁUDIO DO BOT"}
        </span>
      </div>
    </div>
  );
}
