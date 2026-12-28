import type { VideoMediaTarget } from "@soundbot/shared";
import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";

import { mediaTargetLabel } from "../../lib/media-target";
import { videoApi } from "../../lib/video-api";
import { useFeatureUI } from "../../state/feature-ui";
import type { VideoItem, VideoQueueItem } from "../../types/video";

const mutationKey = ["video-operation"];
export function useVideoActions(target: VideoMediaTarget) {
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
      run(
        () => videoApi.play(video, target),
        ["/videos/player", "/videos/history", "/videos/queue", "/queue"],
      ),
    enqueue: (video: VideoItem, overrideTarget?: VideoMediaTarget) => {
      const destination = overrideTarget ?? target;

      return run(
        () => videoApi.enqueue(video, destination),
        ["/queue", "/videos/queue", "/videos/player"],
        `Vídeo adicionado à fila de ${mediaTargetLabel(destination)}.`,
      );
    },
    control: (action: string, body?: unknown) =>
      run(
        () => videoApi.control(action, body, target),
        [
          "/videos/player",
          ...(["next", "previous", "stop", "shuffle"].includes(action)
            ? ["/queue", "/videos/queue", "/videos/history", "/playback/status"]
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
      run(
        () =>
          videoApi.reorder(
            items.map((item) => item.id),
            target,
          ),
        ["/queue", "/videos/queue"],
      ),
    removeQueue: (id: string) => run(() => videoApi.removeQueue(id), ["/queue", "/videos/queue"]),
    clearQueue: () => run(() => videoApi.clearQueue(target), ["/queue", "/videos/queue"]),
  };
}
