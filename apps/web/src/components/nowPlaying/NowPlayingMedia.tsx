import { AudioLines, Music2, VideoOff } from "lucide-react";
import type { RefObject } from "react";

import type { NowPlayingSnapshot } from "../../types/nowPlaying";

interface NowPlayingMediaProps {
  snapshot: NowPlayingSnapshot;
  audioRef: RefObject<HTMLAudioElement | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  listening: boolean;
}

export function NowPlayingMedia({ snapshot, audioRef, videoRef, listening }: NowPlayingMediaProps) {
  const video = snapshot.hasVideo || snapshot.transport?.kind === "web_rtc";

  if (video) {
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
        {!listening && (
          <div className="pointer-events-none absolute inset-0 grid place-items-center bg-[#0b111d]/85 text-slate-400">
            <span className="flex items-center gap-2 text-sm">
              <VideoOff size={20} aria-hidden="true" /> Vídeo local desativado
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
