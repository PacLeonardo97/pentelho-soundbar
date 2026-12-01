import type { PaginatedResponse, UnifiedQueueItem } from "@soundbot/shared";

import { api } from "./api";

export const queueApi = {
  list: (page = 1, signal?: AbortSignal) =>
    api<PaginatedResponse<UnifiedQueueItem>>(`/queue?page=${page}&limit=100`, "GET", undefined, {
      signal,
    }),
  reorder: (ids: string[]) => api("/queue/reorder", "PATCH", { ids }),
  shuffle: () => api("/queue/shuffle", "POST"),
  remove: (id: string) => api(`/queue/${encodeURIComponent(id)}`, "DELETE"),
  clear: () => api("/queue", "DELETE"),
};
