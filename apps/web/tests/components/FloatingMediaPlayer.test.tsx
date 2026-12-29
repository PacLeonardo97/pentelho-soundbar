import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { FloatingMediaPlayer } from "../../src/components/nowPlaying/FloatingMediaPlayer";
import { FloatingPlayerHeaderTrigger } from "../../src/components/nowPlaying/FloatingPlayerHeaderTrigger";
import { api } from "../../src/lib/api";
import { queryKeys } from "../../src/lib/query-keys";
import { useFloatingPlayerStore } from "../../src/state/floating-player";
import type { NowPlayingSnapshot } from "../../src/types/nowPlaying";

vi.mock("../../src/lib/api", () => ({
  api: vi.fn(),
  DEBUG: false,
}));

const LONG_TITLE =
  "Bohemian Rhapsody (Remastered 2011 Live at Wembley Stadium Full Concert Edition With Extended Guitar Solo)";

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
    updatedAt: "2026-12-17T03:00:00.000Z",
  };
}

function musicSnapshot(sessionId = "sess-music-1", title = LONG_TITLE): NowPlayingSnapshot {
  return {
    active: true,
    sessionId,
    mediaType: "music",
    state: "playing",
    title,
    artist: "Queen",
    album: "A Night at the Opera",
    source: "youtube",
    requestedBy: "admin",
    positionMs: 12_000,
    durationMs: 355_000,
    hasVideo: false,
    listeners: 0,
    transport: {
      kind: "http_ogg_opus",
      streamUrl: `/api/now-playing/stream?sessionId=${sessionId}`,
      mimeType: "audio/ogg; codecs=opus",
      audioCodec: "opus",
      sampleRateHz: 48_000,
      channels: 2,
    },
    startedAt: "2026-12-17T03:00:00.000Z",
    updatedAt: "2026-12-17T03:00:05.000Z",
  };
}

function soundSnapshot(sessionId = "sess-sound-1"): NowPlayingSnapshot {
  return {
    active: true,
    sessionId,
    mediaType: "sound",
    state: "playing",
    title: "Buzina",
    source: "soundboard",
    requestedBy: "admin",
    positionMs: 400,
    durationMs: 1_800,
    hasVideo: false,
    listeners: 0,
    transport: {
      kind: "http_ogg_opus",
      streamUrl: `/api/now-playing/stream?sessionId=${sessionId}`,
      mimeType: "audio/ogg; codecs=opus",
      audioCodec: "opus",
      sampleRateHz: 48_000,
      channels: 2,
    },
    startedAt: "2026-12-17T03:01:00.000Z",
    updatedAt: "2026-12-17T03:01:01.000Z",
  };
}

function videoSnapshot(
  sessionId = "sess-video-1",
  ready = true,
  state = "playing",
): NowPlayingSnapshot {
  return {
    active: true,
    sessionId,
    mediaType: "video",
    state,
    title: "Big Buck Bunny",
    source: "torrent",
    requestedBy: null,
    positionMs: 0,
    durationMs: ready ? 596_000 : null,
    hasVideo: true,
    listeners: 0,
    transport: ready
      ? {
          kind: "web_rtc",
          audioCodec: "opus",
          videoCodec: "vp8",
          offerUrl: "/api/now-playing/video/offer",
          answerUrl: "/api/now-playing/video/answer",
          iceUrl: "/api/now-playing/video/ice",
          disconnectUrlTemplate: "/api/now-playing/video/viewers/{viewerId}",
        }
      : null,
    startedAt: "2026-12-17T03:02:00.000Z",
    updatedAt: "2026-12-17T03:02:05.000Z",
  };
}

let client: QueryClient;

beforeEach(() => {
  localStorage.clear();
  useFloatingPlayerStore.getState().resetFromStorage();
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

function renderFloatingShell() {
  return render(
    <QueryClientProvider client={client}>
      <FloatingPlayerHeaderTrigger />
      <FloatingMediaPlayer />
    </QueryClientProvider>,
  );
}

describe("FloatingMediaPlayer global widget", () => {
  it("renders nothing (no widget, no mini player, no header trigger) when no media is active and makes zero HTTP polling requests", async () => {
    client.setQueryData(queryKeys.nowPlaying, idleSnapshot());
    renderFloatingShell();

    expect(screen.queryByTestId("floating-media-player")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Restaurar player flutuante" }),
    ).not.toBeInTheDocument();
    expect(api).not.toHaveBeenCalledWith(
      "/now-playing",
      "GET",
      expect.anything(),
      expect.anything(),
    );
    expect(api).not.toHaveBeenCalled();
  });

  it("truncates title with CSS + tooltip, opens vertical volume popover on hover/focus, hides fullscreen for audio, and keeps a single connection", async () => {
    const user = userEvent.setup();
    client.setQueryData(queryKeys.nowPlaying, musicSnapshot());
    renderFloatingShell();

    const widget = await screen.findByTestId("floating-media-player");
    expect(widget).toHaveAttribute("data-corner", "bottom-right");

    // Full title is preserved in DOM and tooltip (no manual JS truncation) with single-line CSS ellipsis.
    const titleEl = screen.getByTestId("floating-player-title");
    expect(titleEl).toHaveTextContent(LONG_TITLE);
    expect(titleEl).toHaveAttribute("title", LONG_TITLE);
    expect(titleEl).toHaveClass("overflow-hidden", "text-ellipsis", "whitespace-nowrap");

    // Fullscreen button must NOT render for non-video media.
    expect(screen.queryByRole("button", { name: /Tela cheia/i })).not.toBeInTheDocument();

    // Start local listening.
    await user.click(screen.getByRole("button", { name: /Assistir/i }));

    const audio = document.querySelector("audio") as HTMLAudioElement;
    expect(audio).not.toBeNull();
    await waitFor(() => {
      expect(audio.getAttribute("src")).toBe("/api/now-playing/stream?sessionId=sess-music-1");
    });
    expect(HTMLMediaElement.prototype.play).toHaveBeenCalledTimes(1);

    // Resize, minimize and expand — must NOT recreate media connection.
    await user.click(screen.getByRole("button", { name: /Redimensionar player/i }));
    expect(widget).toHaveAttribute("data-size", "large");

    await user.click(screen.getByRole("button", { name: "Minimizar player" }));
    expect(widget).toHaveAttribute("data-minimized", "true");
    expect(document.querySelector("audio")).toBe(audio);
    expect(HTMLMediaElement.prototype.play).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Expandir player" }));
    expect(widget).toHaveAttribute("data-minimized", "false");
    expect(HTMLMediaElement.prototype.play).toHaveBeenCalledTimes(1);

    // Horizontal slider is gone; vertical popover opens on hover/focus above the volume button.
    expect(screen.queryByTestId("floating-volume-popover")).not.toBeInTheDocument();

    const volumeControl = screen.getByTestId("floating-volume-control");
    fireEvent.pointerEnter(volumeControl, { pointerType: "mouse" });

    const popover = await screen.findByTestId("floating-volume-popover");
    expect(popover).toBeInTheDocument();

    const slider = screen.getByRole("slider", { name: "Volume local" });
    expect(slider).toHaveAttribute("aria-orientation", "vertical");

    // Local volume & mute make zero backend API calls.
    const apiCallsBefore = vi.mocked(api).mock.calls.length;
    fireEvent.change(slider, { target: { value: "30" } });
    await waitFor(() => expect(audio.volume).toBeCloseTo(0.3, 2));

    await user.click(screen.getByRole("button", { name: "Mutar áudio local" }));
    await waitFor(() => expect(audio.muted).toBe(true));
    expect(vi.mocked(api).mock.calls.length).toBe(apiCallsBefore);

    // Escape closes the volume popover.
    fireEvent.keyDown(slider, { key: "Escape" });
    expect(screen.queryByTestId("floating-volume-popover")).not.toBeInTheDocument();
  });

  it("closes locally, allows restoring from header while active, hides trigger on idle, and reappears on new session", async () => {
    const user = userEvent.setup();
    client.setQueryData(queryKeys.nowPlaying, soundSnapshot("sess-sound-1"));
    renderFloatingShell();

    expect(await screen.findByText("Buzina")).toBeInTheDocument();
    expect(screen.getByText(/Som · admin/)).toBeInTheDocument();

    // Close locally -> widget hidden, header restore trigger shown.
    await user.click(screen.getByRole("button", { name: "Fechar player local" }));
    expect(screen.queryByTestId("floating-media-player")).not.toBeInTheDocument();

    const restoreBtn = screen.getByRole("button", { name: "Restaurar player flutuante" });
    expect(restoreBtn).toBeInTheDocument();

    // Restore from header -> widget reappears.
    await user.click(restoreBtn);
    expect(await screen.findByTestId("floating-media-player")).toBeInTheDocument();

    // Close again, then transition to idle -> header trigger disappears too.
    await user.click(screen.getByRole("button", { name: "Fechar player local" }));
    expect(screen.getByRole("button", { name: "Restaurar player flutuante" })).toBeInTheDocument();

    client.setQueryData(queryKeys.nowPlaying, idleSnapshot());
    await waitFor(() => {
      expect(screen.queryByTestId("floating-media-player")).not.toBeInTheDocument();
      expect(
        screen.queryByRole("button", { name: "Restaurar player flutuante" }),
      ).not.toBeInTheDocument();
    });

    // New session starts -> widget automatically reappears at saved corner.
    client.setQueryData(queryKeys.nowPlaying, musicSnapshot("sess-music-2"));
    expect(await screen.findByTestId("floating-media-player")).toBeInTheDocument();
  });

  it("toggles native fullscreen exclusively on the video stage, syncs with fullscreenchange, and differentiates video/autoplay states", async () => {
    const user = userEvent.setup();
    client.setQueryData(queryKeys.nowPlaying, videoSnapshot("sess-vid-1", false, "connecting"));
    renderFloatingShell();

    expect(await screen.findByText("Preparando transmissão…")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Assistir/i })).toBeDisabled();

    // Transport becomes ready (even with 0 TeamSpeak viewers).
    client.setQueryData(queryKeys.nowPlaying, videoSnapshot("sess-vid-1", true, "playing"));
    expect(await screen.findByText("Reprodução local desativada por você")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Assistir/i })).toBeEnabled();

    // Video fullscreen button expands ONLY the video stage and syncs with fullscreenchange.
    const videoStage = screen.getByTestId("floating-video-stage");
    const videoEl = videoStage.querySelector("video");
    let fullscreenTarget: Element | null = null;

    const requestFullscreen = vi.fn().mockImplementation(async () => {
      fullscreenTarget = videoStage;
      document.dispatchEvent(new Event("fullscreenchange"));
    });
    const exitFullscreen = vi.fn().mockImplementation(async () => {
      fullscreenTarget = null;
      document.dispatchEvent(new Event("fullscreenchange"));
    });

    Object.defineProperty(videoStage, "requestFullscreen", {
      configurable: true,
      value: requestFullscreen,
    });
    Object.defineProperty(document, "fullscreenElement", {
      configurable: true,
      get: () => fullscreenTarget,
    });
    Object.defineProperty(document, "exitFullscreen", {
      configurable: true,
      value: exitFullscreen,
    });

    const fsButton = screen.getByRole("button", { name: "Tela cheia" });
    expect(fsButton).toHaveAttribute("aria-pressed", "false");

    await user.click(fsButton);
    expect(requestFullscreen).toHaveBeenCalledTimes(1);

    const exitBtn = await screen.findByRole("button", { name: "Sair da tela cheia" });
    expect(exitBtn).toHaveAttribute("aria-pressed", "true");
    expect(videoStage.querySelector("video")).toBe(videoEl);

    // Exiting via button calls document.exitFullscreen() and restores button state.
    await user.click(exitBtn);
    expect(exitFullscreen).toHaveBeenCalledTimes(1);
    expect(await screen.findByRole("button", { name: "Tela cheia" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    expect(videoStage.querySelector("video")).toBe(videoEl);

    // Simulate external Esc exit via fullscreenchange.
    act(() => {
      fullscreenTarget = videoStage;
      document.dispatchEvent(new Event("fullscreenchange"));
    });
    expect(screen.getByRole("button", { name: "Sair da tela cheia" })).toBeInTheDocument();
    act(() => {
      fullscreenTarget = null;
      document.dispatchEvent(new Event("fullscreenchange"));
    });
    expect(screen.getByRole("button", { name: "Tela cheia" })).toBeInTheDocument();

    // Switch to music with NotAllowedError to test autoplay CTA.
    vi.spyOn(HTMLMediaElement.prototype, "play").mockRejectedValueOnce(
      new DOMException("Blocked", "NotAllowedError"),
    );
    client.setQueryData(queryKeys.nowPlaying, musicSnapshot("sess-autoplay"));
    await user.click(await screen.findByRole("button", { name: /Assistir/i }));
    expect(await screen.findByRole("button", { name: "Continuar" })).toBeInTheDocument();
  });

  it("supports Discord http_webm preview, read-only 3-platform queue inspection, and collapsible diagnostics", async () => {
    const user = userEvent.setup();
    vi.mocked(api).mockImplementation(async (path: string) => {
      if (path.startsWith("/videos/queue") && path.includes("target=discord")) {
        return {
          data: [
            {
              id: "q-discord-1",
              video: { id: "v-1", provider: "local", title: "Filme Discord", duration: 125 },
              targetAdapter: "discord",
            },
          ],
          meta: {
            page: 1,
            limit: 100,
            total: 1,
            totalPages: 1,
            hasNextPage: false,
            hasPreviousPage: false,
          },
        };
      }

      if (path.startsWith("/videos/queue") && path.includes("target=web")) {
        return {
          data: [],
          meta: {
            page: 1,
            limit: 100,
            total: 0,
            totalPages: 0,
            hasNextPage: false,
            hasPreviousPage: false,
          },
        };
      }

      if (path === "/now-playing/video/diagnostics") {
        return {
          active: true,
          sessionId: "sess-discord-1",
          target: "discord",
          transport: "http_webm",
          state: "playing",
          resolution: "1280x720",
          fps: 24,
          bitrateKbps: 1200,
          viewers: 2,
          audioCodec: "opus",
          videoCodec: "vp8",
          webm: {
            videoFrames: 120,
            videoKeyframes: 5,
            audioFrames: 240,
            bytesMuxed: 524288,
            viewers: 2,
            lastVideoMs: 5000,
            lastAudioMs: 4990,
            avSkewMs: 10,
          },
        };
      }

      return {
        data: [],
        meta: {
          page: 1,
          limit: 100,
          total: 0,
          totalPages: 0,
          hasNextPage: false,
          hasPreviousPage: false,
        },
      };
    });

    const discordSnapshot: NowPlayingSnapshot = {
      active: true,
      sessionId: "sess-discord-1",
      mediaType: "video",
      target: "discord",
      state: "playing",
      title: "Live Discord Preview",
      source: "local",
      requestedBy: "admin",
      positionMs: 5_000,
      durationMs: 120_000,
      hasVideo: true,
      listeners: 2,
      transport: {
        kind: "http_webm",
        streamUrl: "/api/now-playing/video/stream",
        mimeType: 'video/webm; codecs="vp8, opus"',
        audioCodec: "opus",
        videoCodec: "vp8",
      },
      startedAt: "2026-12-28T00:00:00Z",
      updatedAt: "2026-12-28T00:00:05Z",
    };

    client.setQueryData(queryKeys.nowPlaying, discordSnapshot);
    renderFloatingShell();

    // Active target badge shows Discord and video stage is rendered.
    expect(await screen.findByTestId("floating-player-target")).toHaveTextContent("Discord");
    expect(screen.getByTestId("floating-video-stage")).toBeInTheDocument();

    // Diagnostics section is collapsed by default (zero diagnostics API calls).
    expect(screen.queryByTestId("video-diagnostics-body")).not.toBeInTheDocument();
    expect(
      vi.mocked(api).mock.calls.some(([path]) => path === "/now-playing/video/diagnostics"),
    ).toBe(false);

    // Open "Filas de reprodução" read-only inspector.
    await user.click(screen.getByRole("button", { name: /Filas de reprodução/i }));
    expect(await screen.findByTestId("floating-queues-panel")).toBeInTheDocument();
    expect(await screen.findByText("Filme Discord")).toBeInTheDocument();

    // Switch to Web tab -> shows empty state without any mutation calls.
    await user.click(screen.getByRole("tab", { name: "Web" }));
    expect(await screen.findByText(/Nenhum vídeo na fila de Web/i)).toBeInTheDocument();
    expect(
      vi.mocked(api).mock.calls.every(([, method]) => method === undefined || method === "GET"),
    ).toBe(true);

    // Expand diagnostics -> fetches server diagnostics and differentiates Server vs Player.
    await user.click(screen.getByRole("button", { name: /Diagnóstico da transmissão/i }));
    expect(await screen.findByTestId("video-diagnostics-body")).toBeInTheDocument();
    expect(await screen.findByText("1280x720")).toBeInTheDocument();
    expect(screen.getByText("HTTP WebM (MSE)")).toBeInTheDocument();
    expect(screen.getByText(/Player \(navegador\)/i)).toBeInTheDocument();
  });
});
