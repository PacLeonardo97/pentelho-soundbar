import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../../src/lib/api";
import { Music } from "../../src/pages/music";
import { Sounds } from "../../src/pages/sounds";
import { Videos } from "../../src/pages/videos";

vi.mock("../../src/lib/api", () => ({ api: vi.fn(), DEBUG: false }));

let client: QueryClient;

function mockDefaultApi() {
  vi.mocked(api).mockImplementation(async (path) => {
    if (path.startsWith("/sounds")) {
      return [
        {
          id: 1,
          name: "Buzina",
          original_filename: "buzina.mp3",
          stored_filename: "1.mp3",
          file_path: "1.mp3",
          mime_type: "audio/mpeg",
          size_bytes: 2048,
          duration_ms: 1500,
          volume: path.includes("target=discord") ? 80 : 50,
          created_at: "2026-12-23T00:00:00.000Z",
          updated_at: "2026-12-23T00:00:00.000Z",
        },
      ];
    }

    if (path === "/playback/status") {
      return {
        current: null,
        progressMs: 0,
        volume: 50,
        musicVolume: 25,
        soundVolumes: { teamspeak: 50, discord: 75, web: 60 },
        musicVolumes: { teamspeak: 25, discord: 70, web: 40 },
        paused: false,
        repeat: "off",
      };
    }

    if (path === "/videos/player") {
      return {
        state: "idle",
        available: true,
        currentVideo: null,
        position: 0,
        duration: null,
        volume: 50,
        volumesByTarget: { teamspeak: 50, discord: 60, web: 85 },
        viewers: 0,
        resolution: "1280x720",
        fps: 30,
        bitrateKbps: 1500,
        seekable: false,
        repeat: "off",
      };
    }

    if (path.startsWith("/queue") || path.startsWith("/history") || path.startsWith("/videos")) {
      return {
        data: [],
        meta: {
          page: 1,
          limit: 20,
          total: 0,
          totalPages: 0,
          hasNextPage: false,
          hasPreviousPage: false,
        },
      };
    }

    if (path === "/settings") {
      return {
        musicEnabled: true,
        videoEnabled: true,
        videoLocalEnabled: true,
        videoYoutubeEnabled: true,
        torrentEnabled: false,
      };
    }

    return [];
  });
}

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  vi.mocked(api).mockReset();
  mockDefaultApi();
});

afterEach(() => {
  client.clear();
});

function renderWithProviders(ui: React.ReactNode) {
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter>{ui}</MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("Per-adapter tabs on /sounds, /music, and /videos", () => {
  it("starts /sounds on TeamSpeak and scopes sound play and fetches when switching to Discord", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Sounds />);

    const tsTab = screen.getByRole("tab", { name: "TeamSpeak" });
    const discordTab = screen.getByRole("tab", { name: "Discord" });
    const webTab = screen.getByRole("tab", { name: "Web" });

    expect(tsTab).toHaveAttribute("aria-selected", "true");
    expect(discordTab).toHaveAttribute("aria-selected", "false");
    expect(webTab).toHaveAttribute("aria-selected", "false");

    await user.click(discordTab);
    expect(discordTab).toHaveAttribute("aria-selected", "true");

    await waitFor(() => {
      expect(api).toHaveBeenCalledWith("/sounds?target=discord", "GET", undefined, {
        signal: expect.any(AbortSignal),
      });
      expect(api).toHaveBeenCalledWith("/queue?page=1&limit=100&target=discord", "GET", undefined, {
        signal: expect.any(AbortSignal),
      });
    });

    await user.click(await screen.findByRole("button", { name: "Transmitir Buzina" }));
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith("/playback/play", "POST", {
        soundId: 1,
        target: "discord",
      });
    });
  });

  it("renders TeamSpeak, Discord, and Web tabs on /music starting with TeamSpeak", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Music />);

    expect(screen.getByRole("tab", { name: "TeamSpeak" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Discord" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Web" })).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: "Web" }));
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith("/queue?page=1&limit=100&target=web", "GET", undefined, {
        signal: expect.any(AbortSignal),
      });
    });
  });

  it("renders TeamSpeak, Discord, and Web tabs on /videos starting with TeamSpeak", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Videos />);

    expect(screen.getByRole("tab", { name: "TeamSpeak" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Discord" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Web" })).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: "Discord" }));
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith(
        "/videos/history?page=1&limit=20&target=discord",
        "GET",
        undefined,
        {
          signal: expect.any(AbortSignal),
        },
      );
      expect(api).toHaveBeenCalledWith("/queue?page=1&limit=100&target=discord", "GET", undefined, {
        signal: expect.any(AbortSignal),
      });
    });

    await user.click(screen.getByRole("tab", { name: "Web" }));
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith(
        "/videos/history?page=1&limit=20&target=web",
        "GET",
        undefined,
        {
          signal: expect.any(AbortSignal),
        },
      );
      expect(api).toHaveBeenCalledWith("/queue?page=1&limit=100&target=web", "GET", undefined, {
        signal: expect.any(AbortSignal),
      });
    });
  });
});
