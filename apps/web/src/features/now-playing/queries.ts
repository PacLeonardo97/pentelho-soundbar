import { queryOptions } from "@tanstack/react-query";

import { api, DEBUG } from "../../lib/api";
import { queryKeys } from "../../lib/query-keys";
import { type NowPlayingSnapshot, parseNowPlayingSnapshot } from "../../types/nowPlaying";

const DEBUG_MOCK_TICK_MS = 2_000;

async function fetchDebugNowPlaying(signal?: AbortSignal): Promise<NowPlayingSnapshot> {
  const result = await api<unknown>("/now-playing", "GET", undefined, { signal });

  return parseNowPlayingSnapshot(result);
}

/**
 * Now Playing state is pushed exclusively over the shared `/ws` WebSocket
 * (`now_playing.snapshot`, `now_playing.started`, `now_playing.updated`,
 * `now_playing.ended`, `now_playing.error`, `playback.progress`, `video:progress`).
 * No HTTP polling or `/api/now-playing` requests occur outside `DEBUG` mock mode.
 */
export function nowPlayingQueryOptions() {
  return queryOptions<NowPlayingSnapshot | undefined>({
    queryKey: queryKeys.nowPlaying,
    queryFn: ({ signal }) => (DEBUG ? fetchDebugNowPlaying(signal) : Promise.resolve(undefined)),
    enabled: DEBUG,
    refetchInterval: DEBUG ? DEBUG_MOCK_TICK_MS : false,
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    staleTime: DEBUG ? 0 : Number.POSITIVE_INFINITY,
    gcTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
}
