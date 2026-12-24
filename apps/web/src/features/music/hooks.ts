import type { MediaTarget } from "@soundbot/shared";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { api } from "../../lib/api";
import { queryKeys } from "../../lib/query-keys";
import { useFeatureUI } from "../../state/feature-ui";
import type { MusicTrack, Playlist } from "../../types/music";

type StoredTrack = MusicTrack & { provider_id?: string; duration_ms?: number | null };
type Detail = { playlist: Playlist; tracks: StoredTrack[] };

const normalize = (track: StoredTrack): MusicTrack => ({
  ...track,
  providerId: track.providerId ?? track.provider_id ?? "",
  durationMs: track.durationMs ?? track.duration_ms ?? null,
  playable: Boolean(track.playable),
});
const playlistOptions = (id: string) => ({
  queryKey: queryKeys.playlist(id),
  queryFn: ({ signal }: { signal: AbortSignal }) =>
    api<Detail>(`/music/playlists/${id}`, "GET", undefined, { signal }),
  enabled: Boolean(id),
  staleTime: 15000,
});
function useAction() {
  const mutation = useMutation({
    mutationFn: (operation: () => Promise<unknown>) => operation(),
    onMutate: () => useFeatureUI.getState().setMusicError(""),
    onError: (error) => useFeatureUI.getState().setMusicError(error.message),
  });

  return async <T>(operation: () => Promise<T>) => {
    try {
      return (await mutation.mutateAsync(operation)) as T;
    } catch {
      return undefined;
    }
  };
}

export function useMusicActions(target: MediaTarget = "teamspeak") {
  const client = useQueryClient();
  const run = useAction();
  const refresh = (key: string) => client.invalidateQueries({ queryKey: [key] });

  return {
    addToQueue: (track: MusicTrack) =>
      run(async () => {
        await api("/music/queue", "POST", { url: track.url, target });
        await Promise.all([
          refresh("/queue"),
          refresh("/playback/queue"),
          refresh("/playback/status"),
        ]);
      }),
    saveFavorite: (track: MusicTrack) =>
      run(async () => {
        const resolved = await api<{ id: number }>("/music/resolve", "POST", { url: track.url });
        await api("/music/favorites", "POST", { trackId: resolved.id });
        await refresh("/music/favorites");
      }),
    removeFavorite: (id: number) =>
      run(async () => {
        await api(`/music/favorites/${id}`, "DELETE");
        await refresh("/music/favorites");
      }),
    saveToPlaylist: (track: MusicTrack) =>
      run(async () => {
        const selectedPlaylistId = useFeatureUI.getState().playlistId;
        if (!selectedPlaylistId) return;

        const resolved = await api<{ id: number }>("/music/resolve", "POST", { url: track.url });
        await api(`/music/playlists/${selectedPlaylistId}/tracks`, "POST", {
          trackId: resolved.id,
        });
        await client.invalidateQueries({ queryKey: queryKeys.playlist(selectedPlaylistId) });
      }),
    control: (path: string, body?: unknown, method = "POST") =>
      run(async () => {
        await api(`/playback/${path}`, method, body);
        await refresh("/playback/status");
        if (["shuffle", "skip", "previous", "stop"].includes(path))
          await Promise.all([
            refresh("/queue"),
            refresh("/playback/queue"),
            refresh("/videos/player"),
          ]);
      }),
  };
}

export function useMusicResults(target: MediaTarget = "teamspeak") {
  const search = useFeatureUI((s) => s.musicSearch);
  const actions = useMusicActions(target);
  const query = useQuery<StoredTrack[] | Detail, Error, MusicTrack[]>({
    queryKey: search?.playlistId
      ? queryKeys.playlist(search.playlistId)
      : queryKeys.musicSearch(search?.query ?? "", search?.provider ?? "all"),
    queryFn: ({ signal }) =>
      search?.playlistId
        ? api<Detail>(`/music/playlists/${search.playlistId}`, "GET", undefined, { signal })
        : api<StoredTrack[]>(
            `/music/search?query=${encodeURIComponent(search?.query ?? "")}&provider=${search?.provider ?? "all"}`,
            "GET",
            undefined,
            { signal },
          ),
    select: (value) => (Array.isArray(value) ? value : value.tracks).map(normalize),
    enabled: Boolean(search),
    staleTime: 60000,
  });
  const selectedPlaylistId = useFeatureUI((s) => s.playlistId);

  return {
    ...actions,
    selectedPlaylistId,
    results: query.data ?? [],
    hasSearched: Boolean(search),
  };
}

export function useMusicFavorites(target: MediaTarget = "teamspeak") {
  const query = useApi<StoredTrack[], MusicTrack[]>("/music/favorites", (value) =>
    value.map(normalize),
  );

  return { ...useMusicActions(target), favorites: query.data ?? [] };
}

export function useMusicSearchForm() {
  const client = useQueryClient();
  const mutation = useMutation({
    mutationFn: async (input: { query: string; provider: string; importing: boolean }) => {
      if (input.importing) {
        const detail = await api<Detail>("/music/import", "POST", { url: input.query });
        client.setQueryData(queryKeys.playlist(String(detail.playlist.id)), detail);
        await client.invalidateQueries({ queryKey: ["/music/playlists"] });
        useFeatureUI.getState().setPlaylistId(String(detail.playlist.id));

        return { ...input, playlistId: String(detail.playlist.id) };
      }

      await client.query({
        queryKey: queryKeys.musicSearch(input.query, input.provider),
        queryFn: ({ signal }) =>
          api<MusicTrack[]>(
            `/music/search?query=${encodeURIComponent(input.query)}&provider=${input.provider}`,
            "GET",
            undefined,
            { signal },
          ),
        staleTime: 60000,
      });

      return input;
    },
    onMutate: () => useFeatureUI.getState().setMusicError(""),
    onError: (error) => useFeatureUI.getState().setMusicError(error.message),
    onSuccess: (value) => useFeatureUI.getState().setMusicSearch(value),
  });
  const form = useAppForm({
    defaultValues: { query: "", provider: "all" },
    validators: { onSubmit: z.object({ query: z.string().trim().min(1), provider: z.string() }) },
    onSubmit: ({ value }) =>
      mutation.mutateAsync({ ...value, importing: false }).then(
        () => {},
        () => {},
      ),
  });

  return {
    form,
    searching: mutation.isPending,
    importPlaylist: () => mutation.mutate({ ...form.state.values, importing: true }),
  };
}

export function useMusicPlaylists() {
  const client = useQueryClient();
  const run = useAction();
  const selectedPlaylistId = useFeatureUI((s) => s.playlistId);
  const lists = useApi<Playlist[]>("/music/playlists");
  const detail = useQuery(playlistOptions(selectedPlaylistId));
  const form = useAppForm({
    defaultValues: { name: "" },
    validators: { onSubmit: z.object({ name: z.string().trim().min(1) }) },
    onSubmit: async ({ value }) => {
      const created = await run(() => api<Playlist>("/music/playlists", "POST", value));
      if (created) {
        form.reset();
        useFeatureUI.getState().setPlaylistId(String(created.id));
        await client.invalidateQueries({ queryKey: ["/music/playlists"] });
      }
    },
  });

  return {
    form,
    selectedPlaylistId,
    setSelectedPlaylistId: useFeatureUI.getState().setPlaylistId,
    playlists: lists.data ?? [],
    selectedPlaylist: detail.data,
  };
}
