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

export const videoApi = {
  library: (page: number) => api<VideoList<VideoItem>>(`/videos?${pageQuery(page)}`),
  history: (page: number) => api<VideoList<VideoHistoryItem>>(`/videos/history?${pageQuery(page)}`),
  search: (provider: VideoProvider, query: string, page: number) =>
    api<VideoList<VideoItem>>(
      `/videos/search?provider=${provider}&q=${encodeURIComponent(query)}&${pageQuery(page)}`,
    ),
  player: async () => {
    const status = await api<
      Omit<VideoStatus, "state" | "repeat"> & { state: string; repeat?: VideoStatus["repeat"] }
    >("/videos/player");

    return {
      ...status,
      state: status.state.toLowerCase() as VideoStatus["state"],
      repeat: status.repeat ?? "off",
    };
  },
  queue: (page: number) => api<VideoList<VideoQueueItem>>(`/videos/queue?${pageQuery(page, 100)}`),
  play: (video: VideoItem) => api("/videos/player/play", "POST", videoRequest(video)),
  enqueue: (video: VideoItem) => api("/videos/queue", "POST", videoRequest(video)),
  update: (id: string, title: string, description: string) =>
    api(`/videos/${encodeURIComponent(id)}`, "PATCH", { title, description }),
  remove: (id: string) => api(`/videos/${encodeURIComponent(id)}`, "DELETE"),
  control: (action: string, body?: unknown) => api(`/videos/player/${action}`, "POST", body),
  reorder: (ids: string[]) => api("/videos/queue/reorder", "PATCH", { ids }),
  removeQueue: (id: string) => api(`/videos/queue/${encodeURIComponent(id)}`, "DELETE"),
  clearQueue: () => api("/videos/queue", "DELETE"),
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

  try {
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

      xhr.onerror = () => reject(new Error("Não foi possível enviar o vídeo."));
      xhr.onabort = () => reject(new DOMException("Upload cancelado.", "AbortError"));
      signal.addEventListener("abort", abort, { once: true });
      xhr.send(data);
    });
  } catch (cause) {
    if (!DEBUG || signal.aborted) throw cause;

    return api<VideoItem>("/videos/upload", "POST", data);
  }
}
