import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { HostAdminPanel } from "../../src/components/diagnostics/HostAdminPanel";
import { api } from "../../src/lib/api";

vi.mock("../../src/lib/api", () => ({ api: vi.fn() }));

let client: QueryClient;

beforeEach(() => {
  client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  vi.mocked(api).mockReset();
});

afterEach(() => {
  client.clear();
});

function renderPanel() {
  return render(
    <QueryClientProvider client={client}>
      <HostAdminPanel />
    </QueryClientProvider>,
  );
}

describe("HostAdminPanel", () => {
  it("renders non-docker sections and explains docker commands are unavailable outside Docker", async () => {
    const responses: Record<string, unknown> = {
      "/host-admin/overview": {
        enabled: true,
        runningInDocker: false,
        dockerAvailable: false,
        allowedContainers: [],
        cloudflareConfigured: false,
        n8nConfigured: false,
        teamspeakPanel: {
          enabled: false,
          configured: false,
          connected: false,
          channelId: null,
          messageId: null,
          onlineUsers: 0,
          channelCount: 0,
          lastError: null,
        },
      },
      "/host-admin/status": {
        scope: "host",
        cpuPercent: null,
        cpuDisplay: "N/D",
        memoryUsedBytes: 0,
        memoryTotalBytes: 0,
        memoryDisplay: "N/D",
        temperatureCelsius: null,
        temperatureDisplay: "N/D",
        uptimeSeconds: 0,
        uptimeDisplay: "N/D",
        dockerAvailable: false,
        containersRunning: 0,
        containersTotal: 0,
        containersSummary: "Indisponível (fora de container Docker)",
      },
      "/host-admin/network": { scope: "host", hostname: "macbook", addresses: [], gateway: "N/D" },
      "/host-admin/disk": { scope: "host", entries: [] },
      "/host-admin/audit?limit=20": [],
    };
    vi.mocked(api).mockImplementation((path: string) => Promise.resolve(responses[path] ?? {}));

    renderPanel();

    await waitFor(() => {
      expect(screen.getByText("Docker indisponível (fora de container)")).toBeInTheDocument();
    });
    expect(screen.getByText(/Executando fora de container Docker/)).toBeInTheDocument();
  });

  it("renders clean disabled state when HOST_ADMIN_ENABLED is false", async () => {
    vi.mocked(api).mockResolvedValueOnce({
      enabled: false,
      runningInDocker: true,
      dockerAvailable: false,
      allowedContainers: [],
      cloudflareConfigured: false,
      n8nConfigured: false,
      teamspeakPanel: {
        enabled: false,
        configured: false,
        connected: false,
        channelId: null,
        messageId: null,
        onlineUsers: 0,
        channelCount: 0,
        lastError: null,
      },
    });

    renderPanel();

    await waitFor(() => {
      expect(screen.getByText("Administração do Host (Desativada)")).toBeInTheDocument();
    });
    expect(screen.getByText(/HOST_ADMIN_ENABLED=true/)).toBeInTheDocument();
  });

  it("renders host metrics and disables stop/restart on protected containers", async () => {
    const responses: Record<string, unknown> = {
      "/host-admin/overview": {
        enabled: true,
        runningInDocker: true,
        dockerAvailable: true,
        allowedContainers: ["n8n", "teamspeak-soundbot-server"],
        cloudflareConfigured: false,
        n8nConfigured: false,
        teamspeakPanel: {
          enabled: true,
          configured: true,
          connected: true,
          channelId: "123456789012345678",
          messageId: "987654321098765432",
          onlineUsers: 3,
          channelCount: 4,
          lastError: null,
        },
      },
      "/host-admin/status": {
        scope: "host",
        cpuPercent: 12.5,
        cpuDisplay: "12.5%",
        memoryUsedBytes: 2_147_483_648,
        memoryTotalBytes: 17_179_869_184,
        memoryDisplay: "2.00 GiB / 16.00 GiB",
        temperatureCelsius: 48.2,
        temperatureDisplay: "48.2 °C",
        uptimeSeconds: 90_000,
        uptimeDisplay: "1d 1h 0m",
        dockerAvailable: true,
        containersRunning: 2,
        containersTotal: 2,
        containersSummary: "2 ativos • 0 não ativos • 2 total",
      },
      "/host-admin/containers": {
        available: true,
        running: 2,
        total: 2,
        summary: "2 ativos • 0 não ativos • 2 total",
        entries: [
          {
            name: "n8n",
            state: "running",
            status: "Up 2 hours",
            allowed: true,
            protected: false,
          },
          {
            name: "teamspeak-soundbot-server",
            state: "running",
            status: "Up 2 hours",
            allowed: true,
            protected: true,
          },
        ],
      },
      "/host-admin/network": { scope: "host", hostname: "rpi5", addresses: [], gateway: "N/D" },
      "/host-admin/disk": { scope: "host", entries: [] },
      "/host-admin/audit?limit=20": [],
    };

    vi.mocked(api).mockImplementation((path: string) => Promise.resolve(responses[path] ?? {}));

    renderPanel();

    await waitFor(() => {
      expect(screen.getByText("12.5%")).toBeInTheDocument();
    });
    expect(screen.getByText("Painel TeamSpeak (3 online)")).toBeInTheDocument();
    expect(screen.getByLabelText("Parar n8n")).not.toBeDisabled();
    expect(screen.getByLabelText("Parar teamspeak-soundbot-server")).toBeDisabled();
    expect(screen.getByLabelText("Reiniciar teamspeak-soundbot-server")).toBeDisabled();
  });
});
