import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Action } from "../../src/components/Action";
import { DEFAULT_ACTION_ERROR } from "../../src/lib/error-display";

function renderWithQuery(ui: React.ReactNode) {
  const client = new QueryClient({
    defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
  });

  return render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Action error handling", () => {
  it("renders default actionable error and redacted technical details even without errorHint", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          error: "Upstream falhou com Bearer secret-token-123456 e api_key=topsecret999",
        }),
        { status: 400, headers: { "Content-Type": "application/json" } },
      ),
    );

    renderWithQuery(<Action label="Testar ação" path="/playback/stop" />);

    fireEvent.click(screen.getByRole("button", { name: "Testar ação" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(DEFAULT_ACTION_ERROR);
    expect(alert).toHaveTextContent("Detalhes técnicos");
    expect(alert).not.toHaveTextContent("secret-token-123456");
    expect(alert).not.toHaveTextContent("topsecret999");
    expect(alert).toHaveTextContent("[redacted]");
  });

  it("renders custom errorHint when provided", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(JSON.stringify({ error: "Timeout no servidor" }), {
        status: 504,
        headers: { "Content-Type": "application/json" },
      }),
    );

    renderWithQuery(
      <Action
        label="Conectar"
        path="/bot/connect"
        errorHint="Não foi possível conectar ao TeamSpeak."
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Conectar" }));

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        "Não foi possível conectar ao TeamSpeak.",
      );
    });
  });
});
