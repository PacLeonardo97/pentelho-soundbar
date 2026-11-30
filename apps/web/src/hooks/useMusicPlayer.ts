import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { api } from "../lib/api";
import type { MusicTrack, PlaybackStatus, Playlist, QueueItem } from "../types/music";
import { useApi } from "./useApi";

type StoredTrack = MusicTrack & { provider_id?: string; duration_ms?: number | null };

function normalizeTrack(track: StoredTrack): MusicTrack {
  return {
    ...track,
    providerId: track.providerId ?? track.provider_id ?? "",
    durationMs: track.durationMs ?? track.duration_ms ?? null,
    playable: Boolean(track.playable),
  };
}

export function useMusicPlayer() {
  const queryClient = useQueryClient();
  const status = useApi<PlaybackStatus>("/playback/status");
  const queue = useApi<QueueItem[]>("/playback/queue");
  const favorites = useApi<StoredTrack[]>("/music/favorites");
  const playlists = useApi<Playlist[]>("/music/playlists");

  const [searchText, setSearchText] = useState("");
  const [provider, setProvider] = useState("all");
  const [results, setResults] = useState<MusicTrack[]>([]);
  const [hasSearched, setHasSearched] = useState(false);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState("");
  const [playlistName, setPlaylistName] = useState("");
  const [selectedPlaylistId, setSelectedPlaylistId] = useState("");
  const [seekSeconds, setSeekSeconds] = useState("0");
  const [musicVolume, setMusicVolume] = useState(20);

  const selectedPlaylist = useQuery({
    queryKey: [`/music/playlists/${selectedPlaylistId}`],
    queryFn: () =>
      api<{ playlist: Playlist; tracks: StoredTrack[] }>(`/music/playlists/${selectedPlaylistId}`),
    enabled: Boolean(selectedPlaylistId),
  });

  useEffect(() => {
    if (typeof status.data?.musicVolume === "number") setMusicVolume(status.data.musicVolume);
  }, [status.data?.musicVolume]);

  async function run<T>(action: () => Promise<T>): Promise<T | undefined> {
    setError("");
    try {
      return await action();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));

      return undefined;
    }
  }

  async function search() {
    if (!searchText.trim()) return;
    setSearching(true);

    const found = await run(() =>
      api<MusicTrack[]>(
        `/music/search?query=${encodeURIComponent(searchText)}&provider=${provider}`,
      ),
    );
    if (found) {
      setResults(found);
      setHasSearched(true);
    }

    setSearching(false);
  }

  async function importPlaylist() {
    if (!searchText.trim()) return;
    setSearching(true);

    const imported = await run(() =>
      api<{ playlist: Playlist; tracks: StoredTrack[] }>("/music/import", "POST", {
        url: searchText,
      }),
    );
    if (imported) {
      setSelectedPlaylistId(String(imported.playlist.id));
      setResults(imported.tracks.map(normalizeTrack));
      setHasSearched(true);
      await queryClient.invalidateQueries({ queryKey: ["/music/playlists"] });
    }

    setSearching(false);
  }

  async function addToQueue(track: MusicTrack) {
    const added = await run(() => api("/music/queue", "POST", { url: track.url }));
    if (added) {
      await queryClient.invalidateQueries({ queryKey: ["/playback/queue"] });
      await queryClient.invalidateQueries({ queryKey: ["/playback/status"] });
    }
  }

  async function saveFavorite(track: MusicTrack) {
    const saved = await run(async () => {
      const resolved = await api<{ id: number }>("/music/resolve", "POST", { url: track.url });

      return api("/music/favorites", "POST", { trackId: resolved.id });
    });
    if (saved) await queryClient.invalidateQueries({ queryKey: ["/music/favorites"] });
  }

  async function removeFavorite(id: number) {
    const removed = await run(() => api(`/music/favorites/${id}`, "DELETE"));
    if (removed) await queryClient.invalidateQueries({ queryKey: ["/music/favorites"] });
  }

  async function createPlaylist() {
    if (!playlistName.trim()) return;

    const created = await run(() =>
      api<Playlist>("/music/playlists", "POST", { name: playlistName }),
    );
    if (created) {
      setPlaylistName("");
      setSelectedPlaylistId(String(created.id));
      await queryClient.invalidateQueries({ queryKey: ["/music/playlists"] });
    }
  }

  async function saveToPlaylist(track: MusicTrack) {
    if (!selectedPlaylistId) return;

    const saved = await run(async () => {
      const resolved = await api<{ id: number }>("/music/resolve", "POST", { url: track.url });

      return api(`/music/playlists/${selectedPlaylistId}/tracks`, "POST", { trackId: resolved.id });
    });
    if (saved)
      await queryClient.invalidateQueries({ queryKey: [`/music/playlists/${selectedPlaylistId}`] });
  }

  async function control(path: string, body?: unknown, method = "POST") {
    const done = await run(() => api(`/playback/${path}`, method, body));
    if (done) {
      await queryClient.invalidateQueries({ queryKey: ["/playback/status"] });
      if (path === "shuffle" || path === "skip" || path === "previous" || path === "stop")
        await queryClient.invalidateQueries({ queryKey: ["/playback/queue"] });
    }
  }

  async function commitMusicVolume() {
    if (musicVolume === status.data?.musicVolume) return;

    const updated = await run(() =>
      api<{ volume: number }>("/music/volume", "POST", { volume: musicVolume }),
    );
    if (updated)
      queryClient.setQueryData<PlaybackStatus>(["/playback/status"], (old) =>
        old ? { ...old, musicVolume: updated.volume } : old,
      );
    else if (typeof status.data?.musicVolume === "number") setMusicVolume(status.data.musicVolume);
  }

  async function seek() {
    await control("seek", { positionMs: Math.floor(Number(seekSeconds) * 1000) });
  }

  return {
    searchText,
    setSearchText,
    provider,
    setProvider,
    results,
    hasSearched,
    searching,
    error,
    playlistName,
    setPlaylistName,
    selectedPlaylistId,
    setSelectedPlaylistId,
    playlists: playlists.data ?? [],
    selectedPlaylist: selectedPlaylist.data,
    favorites: (favorites.data ?? []).map(normalizeTrack),
    queue: queue.data ?? [],
    status: status.data,
    musicVolume,
    setMusicVolume,
    seekSeconds,
    setSeekSeconds,
    search,
    importPlaylist,
    addToQueue,
    saveFavorite,
    removeFavorite,
    createPlaylist,
    saveToPlaylist,
    control,
    commitMusicVolume,
    seek,
  };
}

export type MusicPlayerModel = ReturnType<typeof useMusicPlayer>;
