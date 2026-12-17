import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { MusicSearch } from "../../src/components/music/MusicSearch";
import { api } from "../../src/lib/api";
import { queryKeys } from "../../src/lib/query-keys";
import { useFeatureUI } from "../../src/state/feature-ui";

vi.mock("../../src/lib/api", () => ({ api: vi.fn() }));

let client: QueryClient;

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  useFeatureUI.setState({ musicSearch: null, musicError: "" });
  vi.mocked(api).mockResolvedValue([]);
});

afterEach(() => {
  client.clear();
});

describe("MusicSearch query execution", () => {
  it("submits a search through the query client and caches results with an abort signal", async () => {
    const user = userEvent.setup();
    render(
      <QueryClientProvider client={client}>
        <MusicSearch />
      </QueryClientProvider>,
    );

    await user.type(screen.getByRole("textbox", { name: "Nome da música ou URL" }), "lofi mix");
    await user.click(screen.getByRole("button", { name: "Pesquisar", exact: true }));

    await waitFor(() => {
      expect(useFeatureUI.getState().musicSearch).toEqual({
        query: "lofi mix",
        provider: "all",
        importing: false,
      });
    });
    expect(api).toHaveBeenCalledWith(
      "/music/search?query=lofi%20mix&provider=all",
      "GET",
      undefined,
      { signal: expect.any(AbortSignal) },
    );
    expect(client.getQueryData(queryKeys.musicSearch("lofi mix", "all"))).toEqual([]);
    expect(useFeatureUI.getState().musicError).toBe("");
  });

  it("reuses fresh cached results when the same search is submitted again", async () => {
    const user = userEvent.setup();
    render(
      <QueryClientProvider client={client}>
        <MusicSearch />
      </QueryClientProvider>,
    );
    await user.type(
      screen.getByRole("textbox", { name: "Nome da música ou URL" }),
      "cached search",
    );

    const submit = screen.getByRole("button", { name: "Pesquisar", exact: true });
    await user.click(submit);
    await waitFor(() => expect(useFeatureUI.getState().musicSearch?.query).toBe("cached search"));
    useFeatureUI.getState().setMusicSearch(null);
    await user.click(submit);
    await waitFor(() => expect(useFeatureUI.getState().musicSearch?.query).toBe("cached search"));
    expect(api).toHaveBeenCalledTimes(1);
  });
});
