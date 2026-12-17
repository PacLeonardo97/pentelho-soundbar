import { keepPreviousData, queryOptions } from "@tanstack/react-query";

import { api, DEBUG } from "../../lib/api";
import { queryKeys } from "../../lib/query-keys";
import { parseNowPlayingSnapshot } from "../../types/nowPlaying";

export const NOW_PLAYING_POLL_INTERVAL_MS = 2_000;

export async function fetchNowPlaying(signal?: AbortSignal) {
  const result = await api<unknown>("/now-playing", "GET", undefined, { signal });

  return parseNowPlayingSnapshot(result);
}

export function nowPlayingQueryOptions() {
  return queryOptions({
    queryKey: queryKeys.nowPlaying,
    queryFn: ({ signal }) => fetchNowPlaying(signal),
    refetchInterval: NOW_PLAYING_POLL_INTERVAL_MS,
    refetchIntervalInBackground: false,
    staleTime: 0,
    retry: DEBUG ? false : 1,
    placeholderData: keepPreviousData,
  });
}
