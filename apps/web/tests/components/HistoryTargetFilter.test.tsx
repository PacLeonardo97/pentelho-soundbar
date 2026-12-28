import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../../src/lib/api";
import { History } from "../../src/pages/history";

vi.mock("../../src/lib/api", () => ({ api: vi.fn(), DEBUG: false }));

let client: QueryClient;

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  vi.mocked(api).mockResolvedValue({
    data: [
      {
        id: "h-1",
        kind: "sound",
        title: "Peido",
        requested_by: "admin",
        requested_name: "admin",
        source: "web",
        target_adapter: "discord",
        status: "completed",
        played_at: "2026-12-23T21:00:00.000Z",
        error_message: null,
        metadata: {},
        artist: null,
        command_name: null,
      },
    ],
    meta: {
      page: 1,
      limit: 20,
      total: 1,
      totalPages: 1,
      hasNextPage: false,
      hasPreviousPage: false,
    },
  });
});

afterEach(() => {
  client.clear();
});

describe("History destination filter and badges", () => {
  it("renders Destino select in exact order (Tudo, TeamSpeak, Discord, Web), defaults to Tudo, and filters queries", async () => {
    const user = userEvent.setup();
    render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/history"]}>
          <History />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    const select = screen.getByLabelText("Destino") as HTMLSelectElement;
    expect(select.value).toBe("");

    const options = Array.from(select.options).map((option) => ({
      value: option.value,
      label: option.textContent,
    }));
    expect(options).toEqual([
      { value: "", label: "Tudo" },
      { value: "teamspeak", label: "TeamSpeak" },
      { value: "discord", label: "Discord" },
      { value: "web", label: "Web" },
    ]);

    expect(await screen.findByText("Peido")).toBeInTheDocument();
    expect(screen.getByText(/Discord · Painel/)).toBeInTheDocument();

    await user.selectOptions(select, "discord");
    await waitFor(() => {
      expect(api).toHaveBeenCalledWith(
        "/history?page=1&limit=20&target=discord",
        "GET",
        undefined,
        { signal: expect.any(AbortSignal) },
      );
    });
  });
});
