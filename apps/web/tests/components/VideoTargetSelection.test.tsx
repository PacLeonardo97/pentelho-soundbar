import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VideoUploadModal } from "../../src/components/video/VideoUploadModal";
import { api } from "../../src/lib/api";
import { Videos } from "../../src/pages/videos";
import { useFeatureUI } from "../../src/state/feature-ui";

vi.mock("../../src/lib/api", () => ({ api: vi.fn(), DEBUG: false }));

let client: QueryClient;

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  useFeatureUI.getState().setVideoNotice("");
  useFeatureUI.getState().setVideoError("");
  vi.mocked(api).mockReset();
  vi.mocked(api).mockImplementation(async (path, method) => {
    if (path === "/settings") {
      return {
        musicEnabled: true,
        videoEnabled: true,
        videoLocalEnabled: true,
        videoYoutubeEnabled: true,
        torrentEnabled: true,
      };
    }

    if (path === "/videos/torrent/resolve" && method === "POST") {
      return {
        resolutionId: "00000000-0000-7000-8000-000000000123",
        infoHash: "0123456789abcdef0123456789abcdef01234567",
        name: "Demo Torrent",
        totalBytes: 1024 * 1024 * 100,
        peers: 5,
        declaredOnly: true,
        files: {
          data: [],
          meta: {
            page: 1,
            limit: 20,
            total: 0,
            totalPages: 0,
            hasNextPage: false,
            hasPreviousPage: false,
          },
        },
      };
    }

    if (path === "/videos/queue" && method === "POST") {
      return { ok: true };
    }

    if (path === "/videos/player") {
      return {
        state: "idle",
        available: true,
        currentVideo: null,
        position: 0,
        duration: null,
        volume: 50,
        volumesByTarget: { teamspeak: 50, discord: 60, web: 70 },
        viewers: 0,
        resolution: "1280x720",
        fps: 24,
        bitrateKbps: 1500,
        seekable: false,
        repeat: "off",
      };
    }

    if (path === "/playback/status") {
      return {
        current: null,
        progressMs: 0,
        volume: 50,
        musicVolume: 25,
        soundVolumes: { teamspeak: 50, discord: 50, web: 50 },
        musicVolumes: { teamspeak: 25, discord: 25, web: 25 },
        paused: false,
        repeat: "off",
      };
    }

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
  });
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

describe("Video target selection and modal destination propagation", () => {
  it("pre-selects the active tab target in VideoUploadModal and allows changing it before submitting a torrent", async () => {
    const user = userEvent.setup();
    const onQueued = vi.fn();
    const onClose = vi.fn();

    renderWithProviders(
      <VideoUploadModal defaultTarget="teamspeak" onQueued={onQueued} onClose={onClose} />,
    );

    const uploadSelect = screen.getByLabelText("Destino da reprodução");
    expect(uploadSelect).toHaveValue("teamspeak");

    // Switch to Magnet Link tab and verify pre-selection, then manually change to Discord.
    const magnetTab = await screen.findByRole("tab", { name: "Magnet Link" });
    await user.click(magnetTab);

    const torrentSelect = document.getElementById("torrent-target") as HTMLSelectElement;
    expect(torrentSelect.value).toBe("teamspeak");

    await user.selectOptions(torrentSelect, "discord");
    expect(torrentSelect.value).toBe("discord");

    const magnetInput = document.getElementById("torrent-magnet") as HTMLTextAreaElement;
    await user.type(magnetInput, "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567");
    await user.click(screen.getByRole("button", { name: "Buscar informações" }));

    const submitBtn = await screen.findByRole("button", {
      name: "Adicionar à fila (Discord)",
    });
    await waitFor(() => expect(submitBtn).toBeEnabled());
    await user.click(submitBtn);

    await waitFor(() => {
      expect(api).toHaveBeenCalledWith(
        "/videos/queue",
        "POST",
        expect.objectContaining({
          provider: "torrent",
          target: "discord",
          resolutionId: "00000000-0000-7000-8000-000000000123",
        }),
      );
    });
    expect(onQueued).toHaveBeenCalledWith("discord");
    expect(useFeatureUI.getState().videoNotice).toBe("Vídeo adicionado à fila de Discord.");
  });

  it("sends YouTube URL from VideoSearch to the selected Discord tab instead of falling back to TeamSpeak", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Videos />);

    await user.click(screen.getByRole("tab", { name: "Discord" }));

    const providerSelect = document.getElementById("video-provider") as HTMLSelectElement;
    await user.selectOptions(providerSelect, "youtube");

    const queryInput = document.getElementById("video-query") as HTMLInputElement;
    await user.type(queryInput, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");

    await user.click(screen.getByRole("button", { name: "Adicionar URL" }));

    await waitFor(() => {
      expect(api).toHaveBeenCalledWith("/videos/queue", "POST", {
        provider: "youtube",
        sourceUrl: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        target: "discord",
      });
    });
    expect(useFeatureUI.getState().videoNotice).toBe("Vídeo adicionado à fila de Discord.");
  });
});
