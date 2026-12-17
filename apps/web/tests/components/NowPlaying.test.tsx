import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../../src/lib/api";
import { NowPlaying } from "../../src/pages/now-playing";
import type { NowPlayingSnapshot } from "../../src/types/nowPlaying";

vi.mock("../../src/lib/api", () => ({
  api: vi.fn(),
  DEBUG: false,
}));

function idleSnapshot(): NowPlayingSnapshot {
  return {
    active: false,
    sessionId: null,
    mediaType: null,
    state: "idle",
    title: null,
    source: null,
    requestedBy: null,
    positionMs: null,
    durationMs: null,
    hasVideo: false,
    listeners: 0,
    transport: null,
    startedAt: null,
    updatedAt: "2026-12-17T02:10:00.000Z",
  };
}

function musicSnapshot(sessionId = "sess-music-1"): NowPlayingSnapshot {
  return {
    active: true,
    sessionId,
    mediaType: "music",
    state: "playing",
    title: "Bohemian Rhapsody",
    artist: "Queen",
    album: "A Night at the Opera",
    source: "youtube",
    requestedBy: "admin",
    positionMs: 12_000,
    durationMs: 355_000,
    hasVideo: false,
    listeners: 2,
    transport: {
      kind: "http_ogg_opus",
      streamUrl: `/api/now-playing/stream?sessionId=${sessionId}`,
      mimeType: "audio/ogg; codecs=opus",
      audioCodec: "opus",
      sampleRateHz: 48_000,
      channels: 2,
    },
    startedAt: "2026-12-17T02:09:48.000Z",
    updatedAt: "2026-12-17T02:10:00.000Z",
  };
}

let client: QueryClient;

beforeEach(() => {
  localStorage.clear();
  client = new QueryClient({ defaultOptions: { queries: { retry: false, retryDelay: 0 } } });
  vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
});

afterEach(() => {
  client.clear();
  vi.restoreAllMocks();
});

describe("NowPlaying page", () => {
  it("renders idle state and keeps debug panel hidden when DEBUG is false", async () => {
    vi.mocked(api).mockResolvedValue(idleSnapshot());

    render(
      <QueryClientProvider client={client}>
        <NowPlaying />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Nenhuma mídia sendo reproduzida")).toBeInTheDocument();
    expect(screen.queryByText("Cenários de demonstração")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Ouvir localmente/i })).toBeDisabled();
  });

  it("renders error alert when snapshot query fails", async () => {
    vi.mocked(api).mockRejectedValue(new Error("Falha de rede simulada"));

    render(
      <QueryClientProvider client={client}>
        <NowPlaying />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Falha de rede simulada")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Tentar novamente" })).toBeInTheDocument();
  });

  it("plays live Ogg/Opus stream locally and controls volume/mute without backend calls", async () => {
    const user = userEvent.setup();
    vi.mocked(api).mockResolvedValue(musicSnapshot());

    const { unmount } = render(
      <QueryClientProvider client={client}>
        <NowPlaying />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Bohemian Rhapsody")).toBeInTheDocument();
    expect(screen.getByText("Queen")).toBeInTheDocument();

    const listenButton = screen.getByRole("button", { name: /Ouvir localmente/i });
    await user.click(listenButton);

    const audio = document.querySelector("audio") as HTMLAudioElement;
    expect(audio).not.toBeNull();
    await waitFor(() => {
      expect(audio.getAttribute("src")).toBe("/api/now-playing/stream?sessionId=sess-music-1");
    });

    const apiCallsBeforeControls = vi.mocked(api).mock.calls.length;

    const slider = screen.getByRole("slider", { name: "Volume local" });
    fireEvent.change(slider, { target: { value: "35" } });
    await waitFor(() => {
      expect(audio.volume).toBeCloseTo(0.35, 2);
    });

    const muteButton = screen.getByRole("button", { name: "Mutar áudio local" });
    await user.click(muteButton);
    await waitFor(() => {
      expect(audio.muted).toBe(true);
    });

    // Zero backend requests may be triggered by local volume or mute controls.
    expect(vi.mocked(api).mock.calls.length).toBe(apiCallsBeforeControls);

    unmount();
    expect(HTMLMediaElement.prototype.pause).toHaveBeenCalled();
  });

  it("shows autoplay blocked prompt when play() rejects with NotAllowedError", async () => {
    const user = userEvent.setup();
    vi.mocked(api).mockResolvedValue(musicSnapshot("sess-blocked"));
    vi.spyOn(HTMLMediaElement.prototype, "play").mockRejectedValueOnce(
      new DOMException("Blocked by policy", "NotAllowedError"),
    );

    render(
      <QueryClientProvider client={client}>
        <NowPlaying />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Bohemian Rhapsody")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Ouvir localmente/i }));

    expect(
      await screen.findByText(
        "O navegador bloqueou a reprodução automática. Clique em continuar para ouvir.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Continuar" })).toBeInTheDocument();
  });

  it("distinguishes connecting video transport from user-disabled local playback", async () => {
    vi.mocked(api).mockResolvedValue({
      active: true,
      sessionId: "sess-torrent-connecting",
      mediaType: "video",
      state: "connecting",
      title: "Torrent Demo",
      source: "torrent",
      requestedBy: null,
      positionMs: 0,
      durationMs: null,
      hasVideo: true,
      listeners: 0,
      transport: null,
      startedAt: "2026-12-17T03:00:00.000Z",
      updatedAt: "2026-12-17T03:00:01.000Z",
    });

    const { rerender } = render(
      <QueryClientProvider client={client}>
        <NowPlaying />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Preparando transmissão de vídeo…")).toBeInTheDocument();
    expect(screen.queryByText("Vídeo local desativado")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Ouvir localmente/i })).toBeDisabled();

    // Once WebRTC transport is ready, clearly distinguish user-disabled local playback.
    vi.mocked(api).mockResolvedValue({
      active: true,
      sessionId: "sess-torrent-connecting",
      mediaType: "video",
      state: "playing",
      title: "Torrent Demo",
      source: "torrent",
      requestedBy: null,
      positionMs: 1_000,
      durationMs: 120_000,
      hasVideo: true,
      listeners: 0,
      transport: {
        kind: "web_rtc",
        audioCodec: "opus",
        videoCodec: "vp8",
        offerUrl: "/api/now-playing/video/offer",
        answerUrl: "/api/now-playing/video/answer",
        iceUrl: "/api/now-playing/video/ice",
        disconnectUrlTemplate: "/api/now-playing/video/viewers/{viewerId}",
      },
      startedAt: "2026-12-17T03:00:00.000Z",
      updatedAt: "2026-12-17T03:00:05.000Z",
    });

    await client.invalidateQueries();
    rerender(
      <QueryClientProvider client={client}>
        <NowPlaying />
      </QueryClientProvider>,
    );

    expect(
      (await screen.findAllByText("Reprodução local desativada por você")).length,
    ).toBeGreaterThanOrEqual(1);
    expect(screen.getByRole("button", { name: /Ouvir localmente/i })).toBeEnabled();
  });
});
