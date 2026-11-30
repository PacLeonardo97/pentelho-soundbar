import { useStore } from "@tanstack/react-form";
import {
  keepPreviousData,
  useIsMutating,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useCallback, useEffect, useRef } from "react";
import { useSearchParams } from "react-router-dom";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { queryKeys } from "../../lib/query-keys";
import { uploadVideo, videoApi } from "../../lib/video-api";
import { isYouTubeUrl, validateVideoUpload } from "../../lib/video-validation";
import { useFeatureUI } from "../../state/feature-ui";
import type { VideoItem, VideoProvider, VideoQueueItem, VideoStatus } from "../../types/video";

const mutationKey = ["video-operation"];
export function useVideoActions() {
  const client = useQueryClient();
  const busy = useIsMutating({ mutationKey }) > 0;
  const mutation = useMutation({
    mutationKey,
    mutationFn: async ({
      action,
      resources,
    }: {
      action: () => Promise<unknown>;
      resources: string[];
    }) => {
      const result = await action();
      await Promise.all(resources.map((key) => client.invalidateQueries({ queryKey: [key] })));

      return result;
    },
    onMutate: () => {
      useFeatureUI.getState().setVideoError("");
      useFeatureUI.getState().setVideoNotice("");
    },
    onError: (error) => useFeatureUI.getState().setVideoError(error.message),
  });
  const run = async (action: () => Promise<unknown>, resources: string[], notice = "") => {
    if (client.isMutating({ mutationKey })) return false;
    try {
      await mutation.mutateAsync({ action, resources });
      if (notice) useFeatureUI.getState().setVideoNotice(notice);

      return true;
    } catch {
      return false;
    }
  };

  return {
    busy,
    run,
    play: (video: VideoItem) =>
      run(() => videoApi.play(video), ["/videos/player", "/videos/history", "/videos/queue"]),
    enqueue: (video: VideoItem) =>
      run(() => videoApi.enqueue(video), ["/videos/queue"], "Vídeo adicionado à fila."),
    control: (action: string, body?: unknown) =>
      run(
        () => videoApi.control(action, body),
        [
          "/videos/player",
          ...(["next", "previous", "stop"].includes(action)
            ? ["/videos/queue", "/videos/history"]
            : []),
        ],
      ),
    edit: (video: VideoItem, title: string, description: string) =>
      run(
        () => videoApi.update(video.id, title.trim(), description),
        ["/videos", "/videos/search"],
        "Vídeo atualizado.",
      ),
    remove: (video: VideoItem) =>
      run(() => videoApi.remove(video.id), ["/videos", "/videos/search"], "Vídeo excluído."),
    moveQueue: (items: VideoQueueItem[]) =>
      run(() => videoApi.reorder(items.map((item) => item.id)), ["/videos/queue"]),
    removeQueue: (id: string) => run(() => videoApi.removeQueue(id), ["/videos/queue"]),
    clearQueue: () => run(videoApi.clearQueue, ["/videos/queue"]),
  };
}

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

const metadata = (value: VideoStatus) => ({ ...value, position: 0, volume: 0, receivedAt: 0 });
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

export function useVideoSearch() {
  const [params, setParams] = useSearchParams();
  const actions = useVideoActions();
  const results = useVideoResults();
  const form = useAppForm({
    defaultValues: {
      query: params.get("q") ?? "",
      provider: (params.get("provider") === "youtube" ? "youtube" : "local") as VideoProvider,
    },
    validators: {
      onSubmit: z.object({
        query: z.string().trim().min(1),
        provider: z.enum(["local", "youtube"]),
      }),
    },
    onSubmit: () => {
      find();
    },
  });
  const query = useStore(form.store, (s) => s.values.query);
  const provider = useStore(form.store, (s) => s.values.provider);
  const find = useCallback(() => {
    const value = form.state.values;
    setParams(
      (current) => {
        const updated = new URLSearchParams(current);
        if (value.query.trim()) updated.set("q", value.query.trim());
        else updated.delete("q");
        updated.set("provider", value.provider);
        updated.delete("searchPage");

        return updated;
      },
      { replace: true },
    );
  }, [form, setParams]);

  useEffect(() => {
    if(query.trim()===(params.get("q")??"") && provider===(params.get("provider")??"local"))return;

    const timer=window.setTimeout(find,450);

    return ()=>window.clearTimeout(timer);
  },[query,provider,find,params]);

  return {
    ...actions,
    form,
    query,
    provider,
    results: results.results,
    find,
    submitUrl: () => {
      if (!isYouTubeUrl(query.trim())) {
        useFeatureUI.getState().setVideoError("Informe uma URL válida de vídeo do YouTube.");

        return;
      }

      return actions.enqueue({
        id: query.trim(),
        provider: "youtube",
        title: "Vídeo do YouTube",
        sourceUrl: query.trim(),
      });
    },
  };
}

export function useVideoUpload() {
  const actions = useVideoActions();
  const controller = useRef<AbortController | null>(null);
  const mutation = useMutation({
    mutationKey: ["video-upload"],
    mutationFn: async (value: { file: File; title: string; description: string }) => {
      controller.current = new AbortController();
      try {
        validateVideoUpload(value.file);

        return await uploadVideo({
          ...value,
          title: value.title.trim() || value.file.name.replace(/\.[^.]+$/, ""),
          description: value.description.trim(),
          signal: controller.current.signal,
          onProgress: (progress) => useUploadProgress.setState({ progress }),
        });
      } finally {
        controller.current = null;
        useUploadProgress.setState({ progress: null });
      }
    },
    onMutate: () => useUploadProgress.setState({ progress: 0 }),
    onError: (error) => useFeatureUI.getState().setVideoError(error.message),
    onSuccess: async () => {
      useFeatureUI
        .getState()
        .setVideoNotice("Upload concluído. O vídeo será atualizado após o processamento.");
    },
  });
  useEffect(() => () => controller.current?.abort(), []);

  const client = useQueryClient();

  return {
    ...actions,
    uploadProgress: useUploadProgress((s) => s.progress),
    cancelUpload: () => controller.current?.abort(),
    upload: async (file: File, title: string, description: string) => {
      try {
        await mutation.mutateAsync({ file, title, description });
        await Promise.all(
          ["/videos", "/videos/search"].map((key) => client.invalidateQueries({ queryKey: [key] })),
        );

        return true;
      } catch {
        return false;
      }
    },
  };
}

import { create } from "zustand";

const useUploadProgress = create<{ progress: number | null }>(() => ({ progress: null }));
