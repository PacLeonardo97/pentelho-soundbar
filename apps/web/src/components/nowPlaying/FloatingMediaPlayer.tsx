import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

import type { FloatingCorner, FloatingSize } from "../../features/now-playing/preferences";
import { nowPlayingQueryOptions } from "../../features/now-playing/queries";
import { resolveStatusSummary } from "../../features/now-playing/status";
import { useFloatingDrag } from "../../features/now-playing/useFloatingDrag";
import { useNowPlayingPlayback } from "../../features/now-playing/useNowPlayingPlayback";
import { api, DEBUG } from "../../lib/api";
import { cx } from "../../lib/class-names";
import { useFloatingPlayerStore } from "../../state/floating-player";
import type { NowPlayingSnapshot, NowPlayingVideoDiagnostics } from "../../types/nowPlaying";
import {
  FloatingExpandedBody,
  FloatingMediaStage,
  FloatingMiniBody,
  FloatingPlayerChrome,
} from "./FloatingPlayerViews";
import { FloatingQueuesPanel } from "./FloatingQueuesPanel";
import { VideoDiagnosticsPanel } from "./VideoDiagnosticsPanel";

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

function isVideoSnapshot(snapshot: NowPlayingSnapshot | undefined): boolean {
  if (!snapshot) return false;

  return (
    snapshot.hasVideo ||
    snapshot.transport?.kind === "web_rtc" ||
    snapshot.transport?.kind === "http_webm"
  );
}

function buildFallbackDiagnostics(
  snapshot: NowPlayingSnapshot,
  isVideo: boolean,
): NowPlayingVideoDiagnostics | null {
  if (!isVideo) return null;

  const transport = snapshot.transport;

  return {
    active: snapshot.active,
    sessionId: snapshot.sessionId,
    target: snapshot.target ?? null,
    transport: transport?.kind ?? null,
    state: snapshot.state,
    resolution: null,
    fps: null,
    bitrateKbps: null,
    viewers: snapshot.listeners,
    audioCodec: transport && "audioCodec" in transport ? transport.audioCodec : null,
    videoCodec: transport && "videoCodec" in transport ? transport.videoCodec : null,
    webm: null,
  };
}

function computeWidthClass(minimized: boolean, isSound: boolean, size: FloatingSize): string {
  if (minimized) return "w-[300px]";
  if (isSound) return "w-[320px]";

  return sizeWidthClasses[size];
}

function useFullscreenSync(
  stageRef: React.RefObject<HTMLDivElement | null>,
  videoRef: React.RefObject<HTMLVideoElement | null>,
): boolean {
  const [isFullscreen, setIsFullscreen] = useState(false);

  useEffect(() => {
    const syncFullscreen = () => {
      const current = document.fullscreenElement;
      setIsFullscreen(
        Boolean(current && (current === stageRef.current || current === videoRef.current)),
      );
    };

    document.addEventListener("fullscreenchange", syncFullscreen);

    return () => {
      document.removeEventListener("fullscreenchange", syncFullscreen);
    };
  }, [stageRef, videoRef]);

  return isFullscreen;
}

function useVideoDiagnosticsQuery(
  sessionId: string | null,
  enabled: boolean,
  refetchOpen: boolean,
) {
  return useQuery({
    queryKey: ["/now-playing/video/diagnostics", sessionId],
    queryFn: ({ signal }) =>
      api<NowPlayingVideoDiagnostics>("/now-playing/video/diagnostics", "GET", undefined, {
        signal,
      }),
    enabled,
    refetchInterval: refetchOpen ? 2000 : false,
    refetchOnWindowFocus: false,
    retry: false,
  });
}

function canListenToTransport(snapshot: NowPlayingSnapshot): boolean {
  return Boolean(snapshot.transport && snapshot.transport.kind !== "unsupported");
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
  const [queuesOpen, setQueuesOpen] = useState(false);
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);
  const drag = useFloatingDrag(widgetRef, setCorner);

  const sessionId = snapshot?.active ? snapshot.sessionId : null;
  const isVisible = Boolean(sessionId && dismissedSessionId !== sessionId);
  const effectiveListening = isVisible && listening;
  const isVideo = isVideoSnapshot(snapshot);

  const { data: serverDiagnostics, isFetching: diagnosticsLoading } = useVideoDiagnosticsQuery(
    sessionId,
    Boolean(isVisible && isVideo && diagnosticsOpen && !preferences.minimized && !DEBUG),
    diagnosticsOpen,
  );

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

  const isFullscreen = useFullscreenSync(videoStageRef, playback.videoRef);

  if (!isVisible || !snapshot || !sessionId) {
    return null;
  }

  const isSound = snapshot.mediaType === "sound";
  const canListen = canListenToTransport(snapshot);
  const overlay = resolveStatusSummary(
    snapshot,
    effectiveListening,
    playback.status.state,
    playback.status.message,
  );
  const widthClass = computeWidthClass(preferences.minimized, isSound, preferences.size);

  const handleToggleFullscreen = () =>
    toggleVideoFullscreen(videoStageRef.current, playback.videoRef.current);

  const fallbackServerDiagnostics =
    serverDiagnostics ?? buildFallbackDiagnostics(snapshot, isVideo);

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
        target={snapshot.target}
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
        <>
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
            queuesOpen={queuesOpen}
            onToggleListening={() => setListening(!effectiveListening)}
            onToggleMute={toggleMute}
            onVolumeChange={setVolume}
            onRetry={playback.retry}
            onToggleFullscreen={handleToggleFullscreen}
            onNativePip={() => toggleVideoPip(playback.videoRef.current)}
            onToggleQueues={() => setQueuesOpen((prev) => !prev)}
          />

          <FloatingQueuesPanel open={queuesOpen} snapshot={snapshot} />

          {isVideo && (
            <VideoDiagnosticsPanel
              open={diagnosticsOpen}
              onToggle={() => setDiagnosticsOpen((prev) => !prev)}
              server={fallbackServerDiagnostics}
              player={playback.playerMetrics}
              loading={diagnosticsLoading}
            />
          )}
        </>
      )}
    </aside>
  );
}
