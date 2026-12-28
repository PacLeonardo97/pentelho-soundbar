import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../../src/lib/api";
import { Discord } from "../../src/pages/discord";
import type { DiscordStatus } from "../../src/types/api";

vi.mock("../../src/lib/api", () => ({ api: vi.fn(), DEBUG: false }));

let client: QueryClient;

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  vi.mocked(api).mockReset();
});

afterEach(() => {
  client.clear();
});

function renderDiscord() {
  return render(
    <QueryClientProvider client={client}>
      <Discord />
    </QueryClientProvider>,
  );
}

describe("Discord page", () => {
  it("shows disabled guidance when DISCORD_BOT_TOKEN is not configured", async () => {
    const disabled: DiscordStatus = {
      enabled: false,
      connected: false,
      botUsername: null,
      activeGuildId: null,
      activeChannelId: null,
      activeChannelName: null,
      guilds: [],
      lastError: null,
    };
    vi.mocked(api).mockResolvedValue(disabled);

    renderDiscord();

    expect(await screen.findByText("Desativado")).toBeInTheDocument();
    expect(screen.getByText(/Defina a variável DISCORD_BOT_TOKEN/i)).toBeInTheDocument();
  });

  it("lists guilds and voice channels and joins or leaves via REST endpoints", async () => {
    const user = userEvent.setup();
    const connected: DiscordStatus = {
      enabled: true,
      connected: true,
      botUsername: "PentelhoBot",
      activeGuildId: "100",
      activeChannelId: "201",
      activeChannelName: "Sala Geral",
      guilds: [
        {
          id: "100",
          name: "Servidor Teste",
          voiceChannels: [
            { id: "201", name: "Sala Geral", userCount: 2 },
            { id: "202", name: "Música", userCount: 0 },
          ],
        },
      ],
      lastError: null,
    };
    vi.mocked(api).mockImplementation(async (path, method) => {
      if (path === "/discord/status" && method === "GET") return connected;

      return connected;
    });

    renderDiscord();

    expect(await screen.findByText(/Conectado como PentelhoBot/i)).toBeInTheDocument();
    expect(screen.getByText("Servidor Teste")).toBeInTheDocument();
    expect(screen.getByText("2 pessoas no canal")).toBeInTheDocument();
    expect(screen.getByText("Vazio")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "No canal" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith("/discord/join", "POST", {
        guildId: "100",
        channelId: "202",
      });
    });

    await user.click(screen.getByRole("button", { name: "Sair do canal" }));
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith("/discord/leave", "POST", undefined);
    });
  });
});
