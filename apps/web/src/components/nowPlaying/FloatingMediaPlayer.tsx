import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

import type { FloatingCorner, FloatingSize } from "../../features/now-playing/preferences";
import { nowPlayingQueryOptions } from "../../features/now-playing/queries";
import { resolveStatusSummary } from "../../features/now-playing/status";
import { useFloatingDrag } from "../../features/now-playing/useFloatingDrag";
import { useNowPlayingPlayback } from "../../features/now-playing/useNowPlayingPlayback";
import { cx } from "../../lib/class-names";
import { useFloatingPlayerStore } from "../../state/floating-player";
import {
  FloatingExpandedBody,
  FloatingMediaStage,
  FloatingMiniBody,
  FloatingPlayerChrome,
} from "./FloatingPlayerViews";

const cornerClasses: Record<FloatingCorner, string> = {
  "top-left": "top-4 left-4",
  "top-right": "top-4 right-4",
  "bottom-right": "bottom-4 right-4",
  "bottom-left": "bottom-4 left-4",
};

const sizeWidthClasses: Record<FloatingSize, string> = {
  compact: "w-[288px]",
  medium: "w-[360px]",
  large: "w-[460px]",
};

function supportsNativePip(video: HTMLVideoElement | null): boolean {
  return Boolean(
    typeof document !== "undefined" &&
    "pictureInPictureEnabled" in document &&
    document.pictureInPictureEnabled &&
    video &&
    typeof video.requestPictureInPicture === "function",
  );
}

function toggleVideoFullscreen(stage: HTMLDivElement | null, video: HTMLVideoElement | null) {
  if (typeof document === "undefined") return;

  const current = document.fullscreenElement;
  if (current && (current === stage || current === video)) {
    void document.exitFullscreen?.().catch(() => {});

    return;
  }

  const target = stage ?? video;
  if (target && typeof target.requestFullscreen === "function") {
    void target.requestFullscreen().catch(() => {});
  }
}

function toggleVideoPip(video: HTMLVideoElement | null) {
  if (!supportsNativePip(video) || !video) return;
  if (document.pictureInPictureElement === video) {
    void document.exitPictureInPicture?.().catch(() => {});
  } else {
    void video.requestPictureInPicture().catch(() => {});
  }
}

export function FloatingMediaPlayer() {
  const { data: snapshot } = useQuery(nowPlayingQueryOptions());
  const preferences = useFloatingPlayerStore((s) => s.preferences);
  const dismissedSessionId = useFloatingPlayerStore((s) => s.dismissedSessionId);
  const listening = useFloatingPlayerStore((s) => s.listening);
  const setCorner = useFloatingPlayerStore((s) => s.setCorner);
  const cycleSize = useFloatingPlayerStore((s) => s.cycleSize);
  const toggleMinimized = useFloatingPlayerStore((s) => s.toggleMinimized);
  const setVolume = useFloatingPlayerStore((s) => s.setVolume);
  const toggleMute = useFloatingPlayerStore((s) => s.toggleMute);
  const setListening = useFloatingPlayerStore((s) => s.setListening);
  const dismissSession = useFloatingPlayerStore((s) => s.dismissSession);

  const widgetRef = useRef<HTMLElement>(null);
  const videoStageRef = useRef<HTMLDivElement>(null);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const drag = useFloatingDrag(widgetRef, setCorner);

  const sessionId = snapshot?.active ? snapshot.sessionId : null;
  const isVisible = Boolean(sessionId && dismissedSessionId !== sessionId);
  const effectiveListening = isVisible && listening;

  useEffect(() => {
    if (!sessionId && listening) {
      setListening(false);
    }
  }, [listening, sessionId, setListening]);

  const playback = useNowPlayingPlayback({
    snapshot: isVisible ? snapshot : undefined,
    listening: effectiveListening,
    preferences,
  });

  useEffect(() => {
    const syncFullscreen = () => {
      const current = document.fullscreenElement;
      setIsFullscreen(
        Boolean(
          current && (current === videoStageRef.current || current === playback.videoRef.current),
        ),
      );
    };

    document.addEventListener("fullscreenchange", syncFullscreen);

    return () => {
      document.removeEventListener("fullscreenchange", syncFullscreen);
    };
  }, [playback.videoRef]);

  if (!isVisible || !snapshot || !sessionId) {
    return null;
  }

  const isVideo = snapshot.hasVideo || snapshot.transport?.kind === "web_rtc";
  const isSound = snapshot.mediaType === "sound";
  const canListen = Boolean(snapshot.transport && snapshot.transport.kind !== "unsupported");
  const overlay = resolveStatusSummary(
    snapshot,
    effectiveListening,
    playback.status.state,
    playback.status.message,
  );
  const widthClass = preferences.minimized
    ? "w-[300px]"
    : isSound
      ? "w-[320px]"
      : sizeWidthClasses[preferences.size];

  const handleToggleFullscreen = () =>
    toggleVideoFullscreen(videoStageRef.current, playback.videoRef.current);

  return (
    <aside
      ref={widgetRef}
      data-testid="floating-media-player"
      data-corner={preferences.corner}
      data-size={preferences.size}
      data-minimized={preferences.minimized ? "true" : "false"}
      aria-label="Player flutuante Agora tocando"
      className={cx(
        "fixed z-50 max-h-[calc(100dvh-2rem)] max-w-[calc(100vw-2rem)] overflow-visible",
        "rounded-2xl border border-[#344763] bg-[#101725]/95 text-slate-100 shadow-2xl backdrop-blur-md",
        "transition-[width] duration-200 motion-reduce:transition-none",
        cornerClasses[preferences.corner],
        widthClass,
      )}
    >
      <FloatingPlayerChrome
        state={snapshot.state}
        size={preferences.size}
        minimized={preferences.minimized}
        canResize={!preferences.minimized && !isSound}
        onPointerDown={drag.onPointerDown}
        onPointerMove={drag.onPointerMove}
        onPointerEnd={drag.onPointerEnd}
        onCycleSize={cycleSize}
        onToggleMinimized={toggleMinimized}
        onClose={() => dismissSession(sessionId)}
      />

      <FloatingMediaStage
        isVideo={isVideo}
        title={snapshot.title}
        minimized={preferences.minimized}
        isFullscreen={isFullscreen}
        overlay={overlay}
        audioRef={playback.audioRef}
        videoRef={playback.videoRef}
        videoStageRef={videoStageRef}
        onToggleFullscreen={handleToggleFullscreen}
      />

      {preferences.minimized ? (
        <FloatingMiniBody
          isSound={isSound}
          title={snapshot.title}
          canListen={canListen}
          listening={effectiveListening}
          playbackState={playback.status.state}
          overlayLabel={overlay?.label ?? null}
          volume={preferences.volume}
          muted={preferences.muted}
          onToggleListening={() => setListening(!effectiveListening)}
          onToggleMute={toggleMute}
          onVolumeChange={setVolume}
        />
      ) : (
        <FloatingExpandedBody
          snapshot={snapshot}
          isVideo={isVideo}
          isSound={isSound}
          canListen={canListen}
          listening={effectiveListening}
          playbackState={playback.status.state}
          overlay={overlay}
          volume={preferences.volume}
          muted={preferences.muted}
          isFullscreen={isFullscreen}
          canNativePip={supportsNativePip(playback.videoRef.current)}
          onToggleListening={() => setListening(!effectiveListening)}
          onToggleMute={toggleMute}
          onVolumeChange={setVolume}
          onRetry={playback.retry}
          onToggleFullscreen={handleToggleFullscreen}
          onNativePip={() => toggleVideoPip(playback.videoRef.current)}
        />
      )}
    </aside>
  );
}
