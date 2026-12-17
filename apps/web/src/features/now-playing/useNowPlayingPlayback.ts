import { useEffect, useRef, useState } from "react";

import { DEBUG } from "../../lib/api";
import { NOW_PLAYING_DEMO_VIDEO_URL } from "../../mocks/nowPlayingMock";
import type { LocalAudioPreferences } from "./local-volume";
import type { NowPlayingSnapshot } from "../../types/nowPlaying";
import { createWebRtcViewer } from "./webrtc";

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

function watchMedia(element: HTMLMediaElement, update: (status: PlaybackStatus) => void) {
  const playing = () => update({ state: "playing", message: null });
  const buffering = () => update({ state: "buffering", message: "Carregando a transmissão…" });
  const error = () =>
    update({ state: "error", message: "A transmissão foi interrompida. Tente reconectar." });
  element.addEventListener("playing", playing);
  element.addEventListener("waiting", buffering);
  element.addEventListener("stalled", buffering);
  element.addEventListener("error", error);

  return () => {
    element.removeEventListener("playing", playing);
    element.removeEventListener("waiting", buffering);
    element.removeEventListener("stalled", buffering);
    element.removeEventListener("error", error);
  };
}

function clearMedia(element: HTMLMediaElement) {
  element.pause();
  element.removeAttribute("src");
  element.load();
}

export function useNowPlayingPlayback({ snapshot, listening, preferences }: PlaybackOptions) {
  const audioRef = useRef<HTMLAudioElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const [retry, setRetry] = useState(0);
  const [status, setStatus] = useState<PlaybackStatus>({ state: "idle", message: null });
  const transport = snapshot?.transport;
  const active = Boolean(snapshot?.active && snapshot.sessionId && transport);
  const streamUrl = transport?.kind === "http_ogg_opus" ? transport.streamUrl : null;
  const mimeType = transport?.kind === "http_ogg_opus" ? transport.mimeType : null;
  const offerUrl = transport?.kind === "web_rtc" ? transport.offerUrl : null;
  const answerUrl = transport?.kind === "web_rtc" ? transport.answerUrl : null;
  const iceUrl = transport?.kind === "web_rtc" ? transport.iceUrl : null;
  const disconnectUrlTemplate =
    transport?.kind === "web_rtc" ? transport.disconnectUrlTemplate : null;
  const sessionId = snapshot?.sessionId ?? null;
  const unsupported = transport?.kind === "unsupported";

  useEffect(() => {
    for (const media of [audioRef.current, videoRef.current]) {
      if (!media) continue;
      media.volume = preferences.volume / 100;
      media.muted = preferences.muted;
    }
  }, [preferences, sessionId, streamUrl, offerUrl]);

  useEffect(() => {
    if (!active || !listening || !sessionId) {
      setStatus({ state: "idle", message: null });
      return;
    }

    if (unsupported) {
      setStatus({ state: "error", message: "Este tipo de transmissão não é suportado." });
      return;
    }

    if (streamUrl && mimeType) {
      const audio = audioRef.current;
      if (!audio) return;
      if (!audio.canPlayType(mimeType)) {
        setStatus({
          state: "error",
          message: "Este navegador não oferece suporte ao áudio Ogg/Opus.",
        });
        return;
      }

      setStatus({ state: "connecting", message: "Conectando à transmissão de áudio…" });
      const unwatch = watchMedia(audio, setStatus);
      audio.src = streamUrl;
      audio.loop = DEBUG;
      void audio.play().catch((error: unknown) => setStatus(playbackError(error)));

      return () => {
        unwatch();
        clearMedia(audio);
      };
    }

    if (offerUrl && answerUrl && iceUrl && disconnectUrlTemplate) {
      const video = videoRef.current;
      if (!video) return;
      const unwatch = watchMedia(video, setStatus);
      setStatus({ state: "connecting", message: "Conectando à transmissão de vídeo…" });

      if (DEBUG) {
        video.src = NOW_PLAYING_DEMO_VIDEO_URL;
        video.loop = true;
        void video.play().catch((error: unknown) => setStatus(playbackError(error)));

        return () => {
          unwatch();
          clearMedia(video);
        };
      }

      const viewer = createWebRtcViewer({
        transport: {
          kind: "web_rtc",
          audioCodec: "opus",
          videoCodec: "vp8",
          offerUrl,
          answerUrl,
          iceUrl,
          disconnectUrlTemplate,
        },
        video,
        onState: (state, message) => {
          if (state === "connected") setStatus({ state: "playing", message: null });
          if (state === "connecting" || state === "reconnecting")
            setStatus({ state: "connecting", message: message ?? "Reconectando ao vídeo…" });
          if (state === "error") setStatus({ state: "error", message: message ?? null });
        },
      });

      return () => {
        unwatch();
        viewer.close();
        video.pause();
      };
    }

    return undefined;
  }, [
    active,
    answerUrl,
    disconnectUrlTemplate,
    iceUrl,
    listening,
    mimeType,
    offerUrl,
    retry,
    sessionId,
    streamUrl,
    unsupported,
  ]);

  return {
    audioRef,
    videoRef,
    status,
    retry: () => setRetry((value) => value + 1),
  };
}
