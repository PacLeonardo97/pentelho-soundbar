import type { VideoMediaTarget } from "@soundbot/shared";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";

import { queryKeys } from "../../lib/query-keys";
import { videoApi } from "../../lib/video-api";
import type { VideoStatus } from "../../types/video";
import { useMediaQueue } from "../queue/hooks";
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

export function useVideoLibrary(target: VideoMediaTarget = "teamspeak") {
  const [page, setPage] = usePage("libraryPage");
  const library = useQuery({
    queryKey: queryKeys.videoLibrary(page),
    queryFn: ({ signal }) => videoApi.library(page, signal),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(target), library, page, setPage };
}

export function useVideoHistory(target?: VideoMediaTarget) {
  const [historyPage, setHistoryPage] = usePage("historyPage");
  const history = useQuery({
    queryKey: queryKeys.videoHistory(historyPage, target),
    queryFn: ({ signal }) => videoApi.history(historyPage, signal, target),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(target ?? "teamspeak"), history, historyPage, setHistoryPage };
}

export function useVideoResults(target: VideoMediaTarget = "teamspeak") {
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

  return {
    ...useVideoActions(target),
    results,
    hasSearched: Boolean(query),
    searchPage,
    setSearchPage,
  };
}

export function useVideoQueue(target: VideoMediaTarget = "teamspeak") {
  const unified = useMediaQueue(target);

  return {
    ...useVideoActions(target),
    queue: unified.queue,
    busy: unified.busy,
    moveQueue: unified.moveQueue,
    removeQueue: unified.removeQueue,
    clearQueue: unified.clearQueue,
  };
}

const metadata = (value: VideoStatus) => ({
  ...value,
  position: 0,
  volume: 0,
  receivedAt: 0,
  torrent: undefined,
});
export function useVideoStatus(target: VideoMediaTarget = "teamspeak") {
  const status = useQuery({
    queryKey: ["/videos/player"],
    queryFn: ({ signal }) => videoApi.player(signal),
    select: metadata,
    retry: false,
    staleTime: 15000,
  });

  return { ...useVideoActions(target), status: status.data, loading: status.isPending };
}
