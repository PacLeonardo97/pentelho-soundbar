import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";

import { queryKeys } from "../../lib/query-keys";
import { videoApi } from "../../lib/video-api";
import type { VideoStatus } from "../../types/video";
import { useVideoActions } from "./actions";
function usePage(name: string) {
  const [params, setParams] = useSearchParams();
  const value = Number(params.get(name) || 1);
  const page = Number.isSafeInteger(value) && value > 0 ? value : 1;

  return [
    page,
    (next: number) =>
      setParams(
        (current) => {
          const updated = new URLSearchParams(current);
          updated.set(name, String(next));

          return updated;
        },
        { replace: true },
      ),
  ] as const;
}

export function useVideoLibrary() {
  const [page, setPage] = usePage("libraryPage");
  const library = useQuery({
    queryKey: queryKeys.videoLibrary(page),
    queryFn: ({ signal }) => videoApi.library(page, signal),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(), library, page, setPage };
}

export function useVideoHistory() {
  const [historyPage, setHistoryPage] = usePage("historyPage");
  const history = useQuery({
    queryKey: queryKeys.videoHistory(historyPage),
    queryFn: ({ signal }) => videoApi.history(historyPage, signal),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(), history, historyPage, setHistoryPage };
}

export function useVideoResults() {
  const [params] = useSearchParams();
  const [searchPage, setSearchPage] = usePage("searchPage");
  const query = params.get("q") ?? "";
  const provider = params.get("provider") === "youtube" ? "youtube" : "local";
  const results = useQuery({
    queryKey: queryKeys.videoSearch(query, provider, searchPage),
    queryFn: ({ signal }) => videoApi.search(provider, query, searchPage, signal),
    enabled: Boolean(query),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: 30000,
  });

  return { ...useVideoActions(), results, hasSearched: Boolean(query), searchPage, setSearchPage };
}

export function useVideoQueue() {
  const queue = useQuery({
    queryKey: ["/videos/queue"],
    queryFn: async ({ signal }) => {
      const first = await videoApi.queue(1, signal);
      const items = [...first.data];

      for (let next = 2; next <= first.meta.totalPages; next++) {
        signal.throwIfAborted();

        const more = await videoApi.queue(next, signal);
        items.push(...more.data);
      }

      return items;
    },
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(), queue: queue.data ?? [] };
}

const metadata = (value: VideoStatus) => ({
  ...value,
  position: 0,
  volume: 0,
  receivedAt: 0,
  torrent: undefined,
});
export function useVideoStatus() {
  const status = useQuery({
    queryKey: ["/videos/player"],
    queryFn: ({ signal }) => videoApi.player(signal),
    select: metadata,
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(), status: status.data, loading: status.isPending };
}
