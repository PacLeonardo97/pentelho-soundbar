import type { MediaTarget, PaginatedResponse, UnifiedQueueItem } from "@soundbot/shared";

import { api } from "./api";

const targetQuery = (target?: MediaTarget) =>
  target ? `&target=${encodeURIComponent(target)}` : "";
const targetSearch = (target?: MediaTarget) =>
  target ? `?target=${encodeURIComponent(target)}` : "";

export const queueApi = {
  list: (page = 1, signal?: AbortSignal, target?: MediaTarget) =>
    api<PaginatedResponse<UnifiedQueueItem>>(
      `/queue?page=${page}&limit=100${targetQuery(target)}`,
      "GET",
      undefined,
      { signal },
    ),
  reorder: (ids: string[], target?: MediaTarget) =>
    api("/queue/reorder", "PATCH", target ? { ids, target } : { ids }),
  shuffle: (target?: MediaTarget) => api(`/queue/shuffle${targetSearch(target)}`, "POST"),
  remove: (id: string) => api(`/queue/${encodeURIComponent(id)}`, "DELETE"),
  clear: (target?: MediaTarget) => api(`/queue${targetSearch(target)}`, "DELETE"),
};
