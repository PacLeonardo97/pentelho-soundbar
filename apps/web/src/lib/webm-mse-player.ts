/**
 * Shared live WebM (VP8 + Opus) MediaSource Extensions (MSE) player engine.
 *
 * Reused identically by both the public Discord Activity viewer and the private
 * admin Floating Media Player when watching Discord-targeted video broadcasts,
 * ensuring identical transport, decoding, error handling, and diagnostics.
 */

export const LIVE_WEBM_MIME = 'video/webm; codecs="vp8, opus"';

const MAX_BACK_BUFFER_SECONDS = 30;
const MAX_RECONNECT_ATTEMPTS = 5;

export type MsePlayerState =
  "idle" | "connecting" | "buffering" | "playing" | "autoplay_blocked" | "reconnecting" | "error";

export interface PlayerQualityMetrics {
  resolution: string | null;
  effectiveFps: number | null;
  decodedFrames: number | null;
  droppedFrames: number | null;
  bufferSeconds: number | null;
  timeToFirstFrameMs: number | null;
  stalls: number;
  reconnects: number;
  bytesReceived: number;
  lastError: string | null;
}

export interface WebmMsePlayerOptions {
  video: HTMLVideoElement;
  streamUrl: string;
  headers?: () => Record<string, string>;
  onStateChange: (state: MsePlayerState, message: string | null) => void;
  onMetrics?: (metrics: PlayerQualityMetrics) => void;
}

export interface WebmMsePlayerHandle {
  close: () => void;
  reconnect: () => void;
}

class FatalStreamError extends Error {
  readonly status?: number;
  constructor(message: string, status?: number) {
    super(message);
    this.name = "FatalStreamError";
    this.status = status;
  }
}

function waitForBufferUpdate(sourceBuffer: SourceBuffer): Promise<void> {
  if (!sourceBuffer.updating) return Promise.resolve();

  return new Promise((resolve, reject) => {
    const onEnd = () => {
      sourceBuffer.removeEventListener("updateend", onEnd);
      sourceBuffer.removeEventListener("error", onErr);
      resolve();
    };

    const onErr = () => {
      sourceBuffer.removeEventListener("updateend", onEnd);
      sourceBuffer.removeEventListener("error", onErr);
      reject(new Error("Erro no SourceBuffer ao processar segmento WebM."));
    };

    sourceBuffer.addEventListener("updateend", onEnd);
    sourceBuffer.addEventListener("error", onErr);
  });
}

function openMediaSource(mediaSource: MediaSource, signal: AbortSignal): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    const onOpen = () => {
      mediaSource.removeEventListener("sourceopen", onOpen);
      resolve();
    };

    const onAbort = () => {
      mediaSource.removeEventListener("sourceopen", onOpen);
      reject(new DOMException("Aborted", "AbortError"));
    };

    mediaSource.addEventListener("sourceopen", onOpen);
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

function readBufferedAhead(video: HTMLVideoElement): number | null {
  const ranges = video.buffered;
  if (!ranges || ranges.length === 0) return null;

  const now = video.currentTime;

  for (let i = 0; i < ranges.length; i += 1) {
    const start = ranges.start(i);
    const end = ranges.end(i);
    if (now >= start - 0.5 && now <= end + 0.5) {
      return Math.max(0, Number((end - now).toFixed(2)));
    }
  }

  const lastEnd = ranges.end(ranges.length - 1);

  return Math.max(0, Number((lastEnd - now).toFixed(2)));
}

function describeMediaError(video: HTMLVideoElement): string {
  const err = video.error;
  if (!err) return "Erro desconhecido no elemento de vídeo.";

  switch (err.code) {
    case MediaError.MEDIA_ERR_ABORTED:
      return "Reprodução interrompida pelo navegador (MEDIA_ERR_ABORTED).";
    case MediaError.MEDIA_ERR_NETWORK:
      return "Falha de rede durante a decodificação do vídeo (MEDIA_ERR_NETWORK).";
    case MediaError.MEDIA_ERR_DECODE:
      return `Falha ao decodificar o stream WebM VP8/Opus (${err.message || "MEDIA_ERR_DECODE"}).`;
    case MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED:
      return "Formato de stream WebM (VP8/Opus) não suportado pelo navegador.";
    default:
      return err.message || `Erro de mídia (código ${err.code}).`;
  }
}

async function pruneOldBuffer(video: HTMLVideoElement, sourceBuffer: SourceBuffer) {
  if (video.currentTime <= MAX_BACK_BUFFER_SECONDS || sourceBuffer.buffered.length === 0) return;

  const start = sourceBuffer.buffered.start(0);
  const pruneEnd = video.currentTime - MAX_BACK_BUFFER_SECONDS;
  if (pruneEnd > start + 2) {
    sourceBuffer.remove(start, pruneEnd);
    await waitForBufferUpdate(sourceBuffer);
  }
}

async function pumpWebmReader({
  reader,
  sourceBuffer,
  video,
  signal,
  onBytes,
  onAutoplayBlocked,
  onPlayError,
}: {
  reader: ReadableStreamDefaultReader<Uint8Array<ArrayBuffer>>;
  sourceBuffer: SourceBuffer;
  video: HTMLVideoElement;
  signal: AbortSignal;
  onBytes: (count: number) => void;
  onAutoplayBlocked: () => void;
  onPlayError: (message: string) => void;
}) {
  let startedPlayback = false;

  while (!signal.aborted) {
    const { value, done } = await reader.read();
    if (done) break;
    if (!value || value.byteLength === 0) continue;

    onBytes(value.byteLength);
    await waitForBufferUpdate(sourceBuffer);
    if (signal.aborted) break;

    sourceBuffer.appendBuffer(value);
    await waitForBufferUpdate(sourceBuffer);

    if (!startedPlayback && sourceBuffer.buffered.length > 0) {
      startedPlayback = true;

      const rangeStart = sourceBuffer.buffered.start(0);
      if (video.currentTime < rangeStart) video.currentTime = rangeStart;

      void video.play().catch((playErr: unknown) => {
        if (signal.aborted) return;

        if (playErr instanceof DOMException && playErr.name === "NotAllowedError") {
          onAutoplayBlocked();
        } else {
          onPlayError(playErr instanceof Error ? playErr.message : "Falha ao iniciar reprodução.");
        }
      });
    }

    await pruneOldBuffer(video, sourceBuffer);
  }
}

async function openWebmResponse(
  streamUrl: string,
  headers: (() => Record<string, string>) | undefined,
  signal: AbortSignal,
): Promise<ReadableStreamDefaultReader<Uint8Array<ArrayBuffer>>> {
  const response = await fetch(streamUrl, {
    headers: headers ? headers() : undefined,
    credentials: "same-origin",
    signal,
    cache: "no-store",
  });

  if (!response.ok || !response.body) {
    const errBody = (await response.json().catch(() => null)) as { error?: string } | null;
    const msg = errBody?.error ?? `Falha HTTP ${response.status} ao abrir o stream de vídeo.`;
    if (response.status === 401 || response.status === 403) {
      throw new FatalStreamError(msg, response.status);
    }

    throw new Error(msg);
  }

  return response.body.getReader();
}

export function createWebmMsePlayer(options: WebmMsePlayerOptions): WebmMsePlayerHandle {
  const { video, streamUrl, headers, onStateChange, onMetrics } = options;

  let disposed = false;
  let controller: AbortController | null = null;
  let retryTimer: number | null = null;
  let reconnectAttempts = 0;
  let stalls = 0;
  let bytesReceived = 0;
  let lastError: string | null = null;
  let connectStartedAt = performance.now();
  let timeToFirstFrameMs: number | null = null;
  let prevFrames: number | null = null;
  let prevSampleAt: number | null = null;

  const emitMetrics = () => {
    if (!onMetrics || disposed) return;

    const now = performance.now();
    const quality =
      typeof video.getVideoPlaybackQuality === "function" ? video.getVideoPlaybackQuality() : null;
    const decodedFrames = quality ? quality.totalVideoFrames : null;
    const droppedFrames = quality ? quality.droppedVideoFrames : null;

    let effectiveFps: number | null = null;
    if (decodedFrames !== null && prevFrames !== null && prevSampleAt !== null) {
      const elapsedSec = (now - prevSampleAt) / 1000;
      if (elapsedSec > 0.2) {
        effectiveFps = Number((Math.max(0, decodedFrames - prevFrames) / elapsedSec).toFixed(1));
      }
    }

    if (decodedFrames !== null) {
      prevFrames = decodedFrames;
      prevSampleAt = now;
    }

    const resolution =
      video.videoWidth > 0 && video.videoHeight > 0
        ? `${video.videoWidth}x${video.videoHeight}`
        : null;

    onMetrics({
      resolution,
      effectiveFps,
      decodedFrames,
      droppedFrames,
      bufferSeconds: readBufferedAhead(video),
      timeToFirstFrameMs,
      stalls,
      reconnects: reconnectAttempts,
      bytesReceived,
      lastError,
    });
  };

  const onPlaying = () => {
    if (disposed) return;

    if (timeToFirstFrameMs === null) {
      timeToFirstFrameMs = Math.round(performance.now() - connectStartedAt);
    }

    reconnectAttempts = 0;
    lastError = null;
    onStateChange("playing", null);
    emitMetrics();
  };

  const onWaiting = () => {
    if (disposed) return;

    stalls += 1;
    onStateChange("buffering", "Carregando vídeo ao vivo…");
    emitMetrics();
  };

  const onVideoError = () => {
    if (disposed) return;

    lastError = describeMediaError(video);
    onStateChange("error", lastError);
    emitMetrics();
  };

  video.addEventListener("playing", onPlaying);
  video.addEventListener("waiting", onWaiting);
  video.addEventListener("stalled", onWaiting);
  video.addEventListener("error", onVideoError);

  const metricsTimer = window.setInterval(emitMetrics, 1000);

  async function runAttempt() {
    if (disposed) return;

    if (typeof MediaSource === "undefined" || !MediaSource.isTypeSupported(LIVE_WEBM_MIME)) {
      lastError = "Este navegador não oferece suporte a MediaSource WebM (VP8/Opus).";
      onStateChange("error", lastError);
      emitMetrics();

      return;
    }

    controller?.abort();
    controller = new AbortController();

    const signal = controller.signal;

    connectStartedAt = performance.now();
    timeToFirstFrameMs = null;
    onStateChange(reconnectAttempts > 0 ? "reconnecting" : "connecting", "Conectando ao stream…");

    const mediaSource = new MediaSource();
    const objectUrl = URL.createObjectURL(mediaSource);
    video.src = objectUrl;

    try {
      await openMediaSource(mediaSource, signal);

      const sourceBuffer = mediaSource.addSourceBuffer(LIVE_WEBM_MIME);
      const reader = await openWebmResponse(streamUrl, headers, signal);

      await pumpWebmReader({
        reader,
        sourceBuffer,
        video,
        signal,
        onBytes: (count) => {
          bytesReceived += count;
        },
        onAutoplayBlocked: () => {
          if (!disposed) {
            onStateChange("autoplay_blocked", "Clique para iniciar a reprodução com áudio.");
          }
        },
        onPlayError: (msg) => {
          if (!disposed) {
            lastError = msg;
            onStateChange("error", msg);
          }
        },
      });

      if (mediaSource.readyState === "open" && !sourceBuffer.updating) {
        mediaSource.endOfStream();
      }
    } catch (err) {
      if (disposed || signal.aborted) return;

      const message = err instanceof Error ? err.message : "Falha inesperada na reprodução WebM.";
      lastError = message;

      if (err instanceof FatalStreamError || reconnectAttempts >= MAX_RECONNECT_ATTEMPTS) {
        onStateChange("error", message);
        emitMetrics();

        return;
      }

      reconnectAttempts += 1;

      const delayMs = Math.min(8000, 1000 * 2 ** (reconnectAttempts - 1));
      onStateChange(
        "reconnecting",
        `${message} Tentando reconectar (${reconnectAttempts}/${MAX_RECONNECT_ATTEMPTS})…`,
      );
      emitMetrics();

      retryTimer = window.setTimeout(() => {
        void runAttempt();
      }, delayMs);
    } finally {
      URL.revokeObjectURL(objectUrl);
    }
  }

  void runAttempt();

  return {
    reconnect: () => {
      if (disposed) return;

      if (retryTimer !== null) {
        window.clearTimeout(retryTimer);
        retryTimer = null;
      }

      reconnectAttempts = 0;
      lastError = null;
      void runAttempt();
    },
    close: () => {
      disposed = true;
      window.clearInterval(metricsTimer);

      if (retryTimer !== null) {
        window.clearTimeout(retryTimer);
        retryTimer = null;
      }

      controller?.abort();
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("stalled", onWaiting);
      video.removeEventListener("error", onVideoError);
      video.pause();
      video.removeAttribute("src");
      video.load();
    },
  };
}
