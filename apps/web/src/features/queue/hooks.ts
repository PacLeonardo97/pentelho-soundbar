import type { UnifiedQueueItem } from "@soundbot/shared";
import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { queueApi } from "../../lib/queue-api";
import { useFeatureUI } from "../../state/feature-ui";

const mutationKey = ["queue-operation"];

export function useMediaQueue() {
  const client = useQueryClient();
  const busy = useIsMutating({ mutationKey }) > 0;
  const query = useQuery({
    queryKey: ["/queue"],
    queryFn: async ({ signal }) => {
      const first = await queueApi.list(1, signal);
      const items = [...first.data];

      for (let next = 2; next <= first.meta.totalPages; next++) {
        signal.throwIfAborted();

        const more = await queueApi.list(next, signal);
        items.push(...more.data);
      }

      return items;
    },
    retry: false,
    staleTime: 15000,
  });

  const mutation = useMutation({
    mutationKey,
    mutationFn: async ({
      action,
      refreshHistory = false,
    }: {
      action: () => Promise<unknown>;
      refreshHistory?: boolean;
    }) => {
      await action();
      await Promise.all([
        client.invalidateQueries({ queryKey: ["/queue"] }),
        client.invalidateQueries({ queryKey: ["/playback/queue"] }),
        client.invalidateQueries({ queryKey: ["/videos/queue"] }),
        ...(refreshHistory ? [client.invalidateQueries({ queryKey: ["/history"] })] : []),
      ]);
    },
    onError: (error) => {
      useFeatureUI.getState().setVideoError(error.message);
      useFeatureUI.getState().setMusicError(error.message);
    },
  });

  const run = async (action: () => Promise<unknown>, refreshHistory = false) => {
    if (client.isMutating({ mutationKey })) return false;
    try {
      await mutation.mutateAsync({ action, refreshHistory });

      return true;
    } catch {
      return false;
    }
  };

  return {
    queue: query.data ?? [],
    busy,
    moveQueue: (items: UnifiedQueueItem[]) =>
      run(() => queueApi.reorder(items.map((item) => item.id))),
    removeQueue: (id: string) => run(() => queueApi.remove(id), true),
    clearQueue: () => run(queueApi.clear, true),
    shuffleQueue: () => run(queueApi.shuffle),
  };
}
