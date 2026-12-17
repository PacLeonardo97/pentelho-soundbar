import { useEffect, useRef, useState } from "react";

import { DEBUG } from "../../lib/api";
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

export function useNowPlayingPlayback({ snapshot, listening, preferences }: PlaybackOptions) {
  const audioRef = useRef<HTMLAudioElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const preferencesRef = useRef(preferences);
  preferencesRef.current = preferences;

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
      applyLocalAudio(media, preferences);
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

    let cancelled = false;
    const isCancelled = () => cancelled;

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

      const unwatch = watchMedia(audio, isCancelled, setStatus);
      applyLocalAudio(audio, preferencesRef.current);
      audio.src = streamUrl;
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

    if (offerUrl && answerUrl && iceUrl && disconnectUrlTemplate) {
      const video = videoRef.current;
      if (!video) return;

      const unwatch = watchMedia(video, isCancelled, setStatus);
      applyLocalAudio(video, preferencesRef.current);
      setStatus({ state: "connecting", message: "Conectando à transmissão de vídeo…" });

      if (DEBUG) {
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

      const viewer = createWebRtcViewer({
        sessionId,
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
          if (cancelled) return;
          if (state === "connected") setStatus({ state: "playing", message: null });
          if (state === "connecting" || state === "reconnecting")
            setStatus({ state: "connecting", message: message ?? "Reconectando ao vídeo…" });
          if (state === "blocked")
            setStatus({
              state: "blocked",
              message:
                message ??
                "O navegador bloqueou a reprodução automática. Clique em continuar para ouvir.",
            });
          if (state === "error") setStatus({ state: "error", message: message ?? null });
        },
      });

      return () => {
        cancelled = true;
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
