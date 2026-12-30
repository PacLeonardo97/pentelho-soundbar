import type { VideoMediaTarget } from "@soundbot/shared";

import type {
  VideoHistoryItem,
  VideoItem,
  VideoList,
  VideoProvider,
  VideoQueueItem,
  VideoStatus,
} from "../types/video";
import { videoRequest } from "../types/video";
import { api, DEBUG } from "./api";

const pageQuery = (page: number, limit = 20) => `page=${page}&limit=${limit}`;
const targetParam = (target?: VideoMediaTarget) =>
  target ? `&target=${encodeURIComponent(target)}` : "";

export const videoApi = {
  library: (page: number, signal?: AbortSignal) =>
    api<VideoList<VideoItem>>(`/videos?${pageQuery(page)}`, "GET", undefined, { signal }),
  history: (page: number, signal?: AbortSignal, target?: VideoMediaTarget) =>
    api<VideoList<VideoHistoryItem>>(
      `/videos/history?${pageQuery(page)}${targetParam(target)}`,
      "GET",
      undefined,
      { signal },
    ),
  search: (provider: VideoProvider, query: string, page: number, signal?: AbortSignal) =>
    api<VideoList<VideoItem>>(
      `/videos/search?provider=${provider}&q=${encodeURIComponent(query)}&${pageQuery(page)}`,
      "GET",
      undefined,
      { signal },
    ),
  player: async (signal?: AbortSignal) => {
    const status = await api<
      Omit<VideoStatus, "state" | "repeat"> & { state: string; repeat?: VideoStatus["repeat"] }
    >("/videos/player", "GET", undefined, { signal });

    return {
      ...status,
      receivedAt: Date.now(),
      state: status.state.toLowerCase() as VideoStatus["state"],
      repeat: status.repeat ?? "off",
    };
  },
  queue: (page: number, signal?: AbortSignal, target?: VideoMediaTarget) =>
    api<VideoList<VideoQueueItem>>(
      `/queue?kind=video&${pageQuery(page, 100)}${targetParam(target)}`,
      "GET",
      undefined,
      { signal },
    ),
  play: (video: VideoItem, target: VideoMediaTarget) =>
    api("/videos/player/play", "POST", { ...videoRequest(video), target }),
  enqueue: (video: VideoItem, target: VideoMediaTarget) =>
    api("/videos/queue", "POST", { ...videoRequest(video), target }),
  update: (id: string, title: string, description: string) =>
    api(`/videos/${encodeURIComponent(id)}`, "PATCH", { title, description }),
  remove: (id: string) => api(`/videos/${encodeURIComponent(id)}`, "DELETE"),
  control: (action: string, body?: unknown, target?: VideoMediaTarget) => {
    const scoped =
      target && (action === "next" || action === "shuffle")
        ? `?target=${encodeURIComponent(target)}`
        : "";

    return api(`/videos/player/${action}${scoped}`, "POST", body);
  },
  reorder: (ids: string[], target?: VideoMediaTarget) =>
    api("/queue/reorder", "PATCH", target ? { ids, target } : { ids }),
  removeQueue: (id: string) => api(`/queue/${encodeURIComponent(id)}`, "DELETE"),
  clearQueue: (target?: VideoMediaTarget) =>
    api(
      target ? `/queue?kind=video&target=${encodeURIComponent(target)}` : "/queue?kind=video",
      "DELETE",
    ),
};

type UploadOptions = {
  file: File;
  title: string;
  description: string;
  signal: AbortSignal;
  onProgress: (progress: number) => void;
};

function parseUploadResponse(xhr: XMLHttpRequest) {
  const isJson = (xhr.getResponseHeader("content-type") ?? "").includes("application/json");
  if (!isJson) throw new Error(`Resposta inválida do backend (HTTP ${xhr.status}).`);

  const response = JSON.parse(xhr.responseText) as VideoItem | { error?: string };
  if (xhr.status < 200 || xhr.status >= 300)
    throw new Error("error" in response && response.error ? response.error : `HTTP ${xhr.status}`);

  return response as VideoItem;
}

export async function uploadVideo({ file, title, description, signal, onProgress }: UploadOptions) {
  const data = new FormData();
  data.append("file", file);
  data.append("title", title);
  data.append("description", description);

  signal.throwIfAborted();
  if (DEBUG) {
    const result = await api<VideoItem>("/videos/upload", "POST", data, { signal });
    onProgress(100);

    return result;
  }

  return await new Promise<VideoItem>((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    const abort = () => xhr.abort();
    xhr.open("POST", "/api/videos/upload");
    xhr.withCredentials = true;
    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable) onProgress(Math.round((event.loaded / event.total) * 100));
    };

    xhr.onload = () => {
      signal.removeEventListener("abort", abort);
      try {
        resolve(parseUploadResponse(xhr));
      } catch (cause) {
        reject(cause);
      }
    };

    xhr.onerror = () => {
      signal.removeEventListener("abort", abort);
      reject(new Error("Não foi possível enviar o vídeo."));
    };

    xhr.onabort = () => {
      signal.removeEventListener("abort", abort);
      reject(new DOMException("Upload cancelado.", "AbortError"));
    };

    signal.addEventListener("abort", abort, { once: true });
    xhr.send(data);
  });
}
