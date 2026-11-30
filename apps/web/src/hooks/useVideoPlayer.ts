import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

import { uploadVideo, videoApi } from "../lib/video-api";
import { isYouTubeUrl, validateVideoUpload } from "../lib/video-validation";
import type { VideoItem, VideoProvider, VideoQueueItem } from "../types/video";

export function useVideoPlayer() {
  const client = useQueryClient();
  const uploadController = useRef<AbortController | null>(null);
  const [page, setPage] = useState(1);
  const [historyPage, setHistoryPage] = useState(1);
  const [query, setQuery] = useState("");
  const [provider, setProvider] = useState<VideoProvider>("local");
  const [search, setSearch] = useState<{ q: string; provider: VideoProvider } | null>(null);
  const [searchPage, setSearchPage] = useState(1);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [uploadProgress, setUploadProgress] = useState<number | null>(null);

  const status = useQuery({ queryKey: ["/videos/player"], queryFn: videoApi.player, retry: false });
  const library = useQuery({
    queryKey: ["/videos", page],
    queryFn: () => videoApi.library(page),
    retry: false,
  });
  const history = useQuery({
    queryKey: ["/videos/history", historyPage],
    queryFn: () => videoApi.history(historyPage),
    retry: false,
  });
  const results = useQuery({
    queryKey: ["/videos/search", search?.q, search?.provider, searchPage],
    queryFn: () => videoApi.search(search?.provider ?? "local", search?.q ?? "", searchPage),
    enabled: Boolean(search),
    retry: false,
  });
  const queue = useQuery({
    queryKey: ["/videos/queue"],
    queryFn: async () => {
      const first = await videoApi.queue(1);
      const items = [...first.data];

      for (let next = 2; next <= first.meta.totalPages; next += 1) {
        const more = await videoApi.queue(next);
        items.push(...more.data);
      }

      return items;
    },
    retry: false,
  });

  useEffect(() => {
    const value = query.trim();
    if (!value) {
      setSearch(null);

      return;
    }

    const timer = window.setTimeout(() => {
      setSearch({ q: value, provider });
      setSearchPage(1);
    }, 450);

    return () => window.clearTimeout(timer);
  }, [provider, query]);

  async function refresh() {
    await Promise.all(
      ["/videos", "/videos/player", "/videos/queue", "/videos/history", "/videos/search"].map(
        (key) => client.invalidateQueries({ queryKey: [key] }),
      ),
    );
  }

  async function run(action: () => Promise<unknown>, success = "") {
    if (busy) return false;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await action();
      await refresh();
      if (success) setNotice(success);

      return true;
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Não foi possível concluir a operação.");

      return false;
    } finally {
      setBusy(false);
    }
  }

  function find() {
    const value = query.trim();
    if (!value) return;
    setSearch({ q: value, provider });
    setSearchPage(1);
  }

  async function submitUrl() {
    if (!isYouTubeUrl(query.trim())) {
      setError("Informe uma URL válida de vídeo do YouTube.");

      return;
    }

    await enqueue({
      id: query.trim(),
      provider: "youtube",
      title: "Vídeo do YouTube",
      sourceUrl: query.trim(),
    });
  }

  async function upload(file: File, title: string, description: string) {
    validateVideoUpload(file);

    const controller = new AbortController();
    uploadController.current = controller;
    setUploadProgress(0);

    const completed = await run(
      () =>
        uploadVideo({
          file,
          title: title.trim() || file.name.replace(/\.[^.]+$/, ""),
          description: description.trim(),
          signal: controller.signal,
          onProgress: setUploadProgress,
        }),
      "Upload concluído. O vídeo será atualizado após o processamento.",
    );
    uploadController.current = null;
    setUploadProgress(null);
    if (completed) setPage(1);

    return completed;
  }

  async function moveQueue(items: VideoQueueItem[]) {
    return run(() => videoApi.reorder(items.map((item) => item.id)));
  }

  async function enqueue(video: VideoItem) {
    return run(() => videoApi.enqueue(video), "Vídeo adicionado à fila.");
  }

  return {
    status: status.data,
    library,
    history,
    results,
    queue: queue.data ?? [],
    loading: status.isPending || library.isPending || queue.isPending,
    error:
      error ||
      status.error?.message ||
      library.error?.message ||
      queue.error?.message ||
      history.error?.message ||
      "",
    notice,
    busy,
    page,
    setPage,
    historyPage,
    setHistoryPage,
    query,
    setQuery,
    provider,
    setProvider,
    searchPage,
    setSearchPage,
    hasSearched: Boolean(search),
    uploadProgress,
    find,
    submitUrl,
    upload,
    cancelUpload: () => uploadController.current?.abort(),
    play: (video: VideoItem) => run(() => videoApi.play(video)),
    enqueue,
    edit: (video: VideoItem, title: string, description: string) =>
      run(() => videoApi.update(video.id, title.trim(), description), "Vídeo atualizado."),
    remove: (video: VideoItem) => run(() => videoApi.remove(video.id), "Vídeo excluído."),
    control: (action: string, body?: unknown) => run(() => videoApi.control(action, body)),
    moveQueue,
    removeQueue: (id: string) => run(() => videoApi.removeQueue(id)),
    clearQueue: () => run(videoApi.clearQueue),
  };
}

export type VideoModel = ReturnType<typeof useVideoPlayer>;
