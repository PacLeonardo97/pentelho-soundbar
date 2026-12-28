import { useEffect, useRef, useState } from "react";

import { DEBUG } from "../../lib/api";
import {
  createWebmMsePlayer,
  type MsePlayerState,
  type PlayerQualityMetrics,
} from "../../lib/webm-mse-player";
import { NOW_PLAYING_DEMO_VIDEO_URL } from "../../mocks/nowPlayingMock";
import type { NowPlayingSnapshot } from "../../types/nowPlaying";
import type { FloatingPlayerPreferences } from "./preferences";
import { createWebRtcViewer } from "./webrtc";

type LocalAudioPreferences = Pick<FloatingPlayerPreferences, "volume" | "muted">;

export type LocalPlaybackState =
  "idle" | "connecting" | "playing" | "buffering" | "blocked" | "error";

interface PlaybackStatus {
  state: LocalPlaybackState;
  message: string | null;
}

interface PlaybackOptions {
  snapshot: NowPlayingSnapshot | undefined;
  listening: boolean;
  preferences: LocalAudioPreferences;
}

function playbackError(error: unknown): PlaybackStatus {
  if (error instanceof DOMException && error.name === "NotAllowedError") {
    return {
      state: "blocked",
      message: "O navegador bloqueou a reprodução automática. Clique em continuar para ouvir.",
    };
  }

  return {
    state: "error",
    message: error instanceof Error ? error.message : "Não foi possível iniciar a escuta local.",
  };
}

function applyLocalAudio(element: HTMLMediaElement, preferences: LocalAudioPreferences) {
  element.volume = preferences.volume / 100;
  element.muted = preferences.muted;
}

function watchMedia(
  element: HTMLMediaElement,
  isCancelled: () => boolean,
  update: (status: PlaybackStatus) => void,
) {
  const playing = () => {
    if (!isCancelled()) update({ state: "playing", message: null });
  };

  const buffering = () => {
    if (!isCancelled()) update({ state: "buffering", message: "Carregando a transmissão…" });
  };

  const error = () => {
    if (!isCancelled())
      update({ state: "error", message: "A transmissão foi interrompida. Tente reconectar." });
  };

  const ended = () => {
    if (!isCancelled() && !DEBUG)
      update({ state: "connecting", message: "Aguardando próxima transmissão…" });
  };

  element.addEventListener("playing", playing);
  element.addEventListener("waiting", buffering);
  element.addEventListener("stalled", buffering);
  element.addEventListener("error", error);
  element.addEventListener("ended", ended);

  return () => {
    element.removeEventListener("playing", playing);
    element.removeEventListener("waiting", buffering);
    element.removeEventListener("stalled", buffering);
    element.removeEventListener("error", error);
    element.removeEventListener("ended", ended);
  };
}

function clearMedia(element: HTMLMediaElement) {
  element.pause();
  element.removeAttribute("src");
  element.load();
}

function mapMseState(nextState: MsePlayerState, message: string | null): PlaybackStatus {
  if (nextState === "playing") return { state: "playing", message: null };
  if (nextState === "connecting" || nextState === "reconnecting") {
    return { state: "connecting", message: message ?? "Conectando ao vídeo…" };
  }

  if (nextState === "buffering") {
    return { state: "buffering", message: message ?? "Carregando a transmissão…" };
  }

  if (nextState === "autoplay_blocked") {
    return {
      state: "blocked",
      message:
        message ?? "O navegador bloqueou a reprodução automática. Clique em continuar para ouvir.",
    };
  }

  if (nextState === "error") {
    return { state: "error", message: message ?? "Erro na reprodução de vídeo." };
  }

  return { state: "idle", message: null };
}

function startWebRtcMetricsTracker(
  video: HTMLVideoElement,
  isCancelled: () => boolean,
  onMetrics: (metrics: PlayerQualityMetrics) => void,
) {
  const connectStartedAt = performance.now();
  let timeToFirstFrameMs: number | null = null;
  let stalls = 0;
  let reconnects = 0;
  let lastError: string | null = null;
  let prevFrames: number | null = null;
  let prevSampleAt: number | null = null;

  const onPlaying = () => {
    if (timeToFirstFrameMs === null) {
      timeToFirstFrameMs = Math.round(performance.now() - connectStartedAt);
    }
  };

  const onWaiting = () => {
    stalls += 1;
  };

  video.addEventListener("playing", onPlaying);
  video.addEventListener("waiting", onWaiting);

  const timer = window.setInterval(() => {
    if (isCancelled()) return;

    const now = performance.now();
    const quality =
      typeof video.getVideoPlaybackQuality === "function" ? video.getVideoPlaybackQuality() : null;
    const decodedFrames = quality ? quality.totalVideoFrames : null;
    const droppedFrames = quality ? quality.droppedVideoFrames : null;
    let effectiveFps: number | null = null;

    if (decodedFrames !== null && prevFrames !== null && prevSampleAt !== null) {
      const dt = (now - prevSampleAt) / 1000;
      if (dt > 0.2) {
        effectiveFps = Number((Math.max(0, decodedFrames - prevFrames) / dt).toFixed(1));
      }
    }

    if (decodedFrames !== null) {
      prevFrames = decodedFrames;
      prevSampleAt = now;
    }

    onMetrics({
      resolution:
        video.videoWidth > 0 && video.videoHeight > 0
          ? `${video.videoWidth}x${video.videoHeight}`
          : null,
      effectiveFps,
      decodedFrames,
      droppedFrames,
      bufferSeconds: null,
      timeToFirstFrameMs,
      stalls,
      reconnects,
      bytesReceived: 0,
      lastError,
    });
  }, 1000);

  return {
    recordReconnect: () => {
      reconnects += 1;
    },
    setError: (err: string | null) => {
      lastError = err;
    },
    stop: () => {
      window.clearInterval(timer);
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("waiting", onWaiting);
    },
  };
}

export function useNowPlayingPlayback({ snapshot, listening, preferences }: PlaybackOptions) {
  const audioRef = useRef<HTMLAudioElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const preferencesRef = useRef(preferences);
  preferencesRef.current = preferences;

  const [retry, setRetry] = useState(0);
  const [status, setStatus] = useState<PlaybackStatus>({ state: "idle", message: null });
  const [playerMetrics, setPlayerMetrics] = useState<PlayerQualityMetrics | null>(null);
  const transport = snapshot?.transport;
  const active = Boolean(snapshot?.active && snapshot.sessionId && transport);
  const sessionId = snapshot?.sessionId ?? null;

  useEffect(() => {
    for (const media of [audioRef.current, videoRef.current]) {
      if (!media) continue;
      applyLocalAudio(media, preferences);
    }
  }, [preferences, sessionId, transport]);

  useEffect(() => {
    if (!active || !listening || !sessionId || !transport) {
      setStatus({ state: "idle", message: null });
      setPlayerMetrics(null);

      return;
    }

    if (transport.kind === "unsupported") {
      setStatus({ state: "error", message: "Este tipo de transmissão não é suportado." });

      return;
    }

    let cancelled = false;
    const isCancelled = () => cancelled;

    if (transport.kind === "http_ogg_opus") {
      const audio = audioRef.current;
      if (!audio) return;
      if (!audio.canPlayType(transport.mimeType)) {
        setStatus({
          state: "error",
          message: "Este navegador não oferece suporte ao áudio Ogg/Opus.",
        });

        return;
      }

      setStatus({ state: "connecting", message: "Conectando à transmissão de áudio…" });

      const unwatch = watchMedia(audio, isCancelled, setStatus);
      applyLocalAudio(audio, preferencesRef.current);
      audio.src = transport.streamUrl;
      audio.loop = DEBUG;
      void audio.play().catch((error: unknown) => {
        if (!cancelled) setStatus(playbackError(error));
      });

      return () => {
        cancelled = true;
        unwatch();
        clearMedia(audio);
      };
    }

    const video = videoRef.current;
    if (!video) return;

    applyLocalAudio(video, preferencesRef.current);
    setStatus({ state: "connecting", message: "Conectando à transmissão de vídeo…" });

    if (DEBUG) {
      const unwatch = watchMedia(video, isCancelled, setStatus);
      video.src = NOW_PLAYING_DEMO_VIDEO_URL;
      video.loop = true;
      void video.play().catch((error: unknown) => {
        if (!cancelled) setStatus(playbackError(error));
      });

      return () => {
        cancelled = true;
        unwatch();
        clearMedia(video);
      };
    }

    if (transport.kind === "http_webm") {
      const handle = createWebmMsePlayer({
        video,
        streamUrl: transport.streamUrl,
        onStateChange: (nextState, message) => {
          if (!cancelled) setStatus(mapMseState(nextState, message));
        },
        onMetrics: (metrics) => {
          if (!cancelled) setPlayerMetrics(metrics);
        },
      });

      return () => {
        cancelled = true;
        handle.close();
      };
    }

    const unwatch = watchMedia(video, isCancelled, setStatus);
    const tracker = startWebRtcMetricsTracker(video, isCancelled, setPlayerMetrics);

    const viewer = createWebRtcViewer({
      sessionId,
      transport,
      video,
      onState: (state, message) => {
        if (cancelled) return;
        if (state === "connected") {
          tracker.setError(null);
          setStatus({ state: "playing", message: null });
        } else if (state === "connecting" || state === "reconnecting") {
          if (state === "reconnecting") tracker.recordReconnect();
          setStatus({ state: "connecting", message: message ?? "Reconectando ao vídeo…" });
        } else if (state === "blocked") {
          setStatus({
            state: "blocked",
            message:
              message ??
              "O navegador bloqueou a reprodução automática. Clique em continuar para ouvir.",
          });
        } else if (state === "error") {
          tracker.setError(message ?? "Falha na conexão WebRTC.");
          setStatus({ state: "error", message: message ?? null });
        }
      },
    });

    return () => {
      cancelled = true;
      tracker.stop();
      unwatch();
      viewer.close();
      video.pause();
    };
  }, [active, listening, retry, sessionId, transport]);

  return {
    audioRef,
    videoRef,
    status,
    playerMetrics,
    retry: () => setRetry((value) => value + 1),
  };
}
