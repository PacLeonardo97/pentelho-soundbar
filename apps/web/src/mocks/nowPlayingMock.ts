import type { NowPlayingSnapshot, NowPlayingTransport } from "../types/nowPlaying";

export const NOW_PLAYING_DEMO_AUDIO_URL = "/demo/now-playing-sample.ogg";
export const NOW_PLAYING_DEMO_VIDEO_URL = "/demo/now-playing-sample.webm";

export const nowPlayingMockScenarios = [
  "idle",
  "music",
  "sound",
  "video",
  "loading",
  "error",
  "reconnecting",
  "switching",
] as const;

export type NowPlayingMockScenario = (typeof nowPlayingMockScenarios)[number];

let scenario: NowPlayingMockScenario = "music";
let scenarioStartedAt = Date.now();

const httpTransport = (): NowPlayingTransport => ({
  kind: "http_ogg_opus",
  streamUrl: NOW_PLAYING_DEMO_AUDIO_URL,
  mimeType: "audio/ogg; codecs=opus",
  audioCodec: "opus",
  sampleRateHz: 48_000,
  channels: 2,
});

const webRtcTransport = (): NowPlayingTransport => ({
  kind: "web_rtc",
  audioCodec: "opus",
  videoCodec: "vp8",
  offerUrl: "/api/now-playing/video/offer",
  answerUrl: "/api/now-playing/video/answer",
  iceUrl: "/api/now-playing/video/ice",
  disconnectUrlTemplate: "/api/now-playing/video/viewers/{viewerId}",
});

function mediaSnapshot(
  kind: "music" | "sound" | "video",
  elapsedMs: number,
  cycle = 0,
): NowPlayingSnapshot {
  const durationMs = kind === "sound" ? 8_000 : kind === "video" ? 30_000 : 180_000;
  const sessionId = `mock-${kind}-${cycle}`;
  const common = {
    active: true,
    sessionId,
    mediaType: kind,
    state: "playing",
    source:
      kind === "sound"
        ? "Soundboard local"
        : kind === "video"
          ? "Biblioteca de vídeos"
          : "YouTube Music",
    requestedBy: kind === "sound" ? "Marina" : "Leonardo",
    positionMs: Math.min(elapsedMs, durationMs),
    durationMs,
    hasVideo: kind === "video",
    listeners: 3 + (Math.floor(elapsedMs / 4_000) % 3),
    transport: kind === "video" ? webRtcTransport() : httpTransport(),
    startedAt: new Date(scenarioStartedAt).toISOString(),
    updatedAt: new Date().toISOString(),
  };

  if (kind === "music") {
    return {
      ...common,
      title: "Horizonte de Sintetizadores",
      artist: "Pentelho Demo Ensemble",
      album: "Sinais da Madrugada",
    };
  }

  if (kind === "sound") {
    return { ...common, title: "Tambor de chamada", artist: null, album: null };
  }

  return { ...common, title: "Demonstração visual do SoundBot", artist: null, album: null };
}

function currentSnapshot(): NowPlayingSnapshot {
  const elapsedMs = Math.max(0, Date.now() - scenarioStartedAt);
  if (scenario === "idle") {
    return {
      active: false,
      sessionId: null,
      mediaType: null,
      state: "idle",
      title: null,
      artist: null,
      album: null,
      source: null,
      requestedBy: null,
      positionMs: null,
      durationMs: null,
      hasVideo: false,
      listeners: 0,
      transport: null,
      startedAt: null,
      updatedAt: new Date().toISOString(),
    };
  }

  if (scenario === "switching") {
    const cycle = Math.floor(elapsedMs / 5_000);
    const kinds = ["music", "sound", "video"] as const;
    const kind = kinds[cycle % kinds.length] ?? "music";

    return mediaSnapshot(kind, elapsedMs % 5_000, cycle);
  }

  if (scenario === "reconnecting") {
    return {
      ...mediaSnapshot("music", elapsedMs),
      state: "reconnecting",
      title: "Reconectando à transmissão",
    };
  }

  return mediaSnapshot(
    scenario === "sound" || scenario === "video" ? scenario : "music",
    elapsedMs,
  );
}

export function getNowPlayingMockScenario(): NowPlayingMockScenario {
  return scenario;
}

export function setNowPlayingMockScenario(next: NowPlayingMockScenario): void {
  scenario = next;
  scenarioStartedAt = Date.now();
}

export const nowPlayingMock = {
  async handle(path: string, method: string): Promise<NowPlayingSnapshot> {
    if (path !== "/now-playing" || method !== "GET") {
      throw new Error(`Mock não implementado: ${method} ${path}`);
    }

    if (scenario === "error") throw new Error("Falha simulada ao consultar a reprodução atual.");
    if (scenario === "loading") {
      await new Promise((resolve) => setTimeout(resolve, 1_200));
      scenario = "music";
      scenarioStartedAt = Date.now();
    }

    return currentSnapshot();
  },
};
