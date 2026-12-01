import { useMutation, useQueryClient } from "@tanstack/react-query";

import { useMusicActions } from "../features/music/hooks";
import { useMediaQueue } from "../features/queue/hooks";
import { api } from "../lib/api";
import { useFeatureUI } from "../state/feature-ui";
import type { PlaybackStatus } from "../types/music";
import { useApi } from "./useApi";

const metadata = (status: PlaybackStatus) => ({
  ...status,
  progressMs: 0,
  musicVolume: 0,
  receivedAt: 0,
});
export function useMusicPlayer() {
  const status = useApi<PlaybackStatus>("/playback/status", metadata);
  const { queue } = useMediaQueue();
  const actions = useMusicActions();

  return {
    ...actions,
    status: status.data,
    queue,
    seek: (seconds: string) =>
      actions.control("seek", { positionMs: Math.floor(Number(seconds) * 1000) }),
  };
}

export type MusicPlayerModel = ReturnType<typeof useMusicPlayer>;

export function useMusicVolume() {
  const client = useQueryClient();
  const volumeMutation = useMutation({
    mutationFn: (volume: number) => api<{ volume: number }>("/music/volume", "POST", { volume }),
    onSuccess: (result) =>
      client.setQueryData<PlaybackStatus>(["/playback/status"], (old) =>
        old ? { ...old, musicVolume: result.volume } : old,
      ),
    onError: (error) => useFeatureUI.getState().setMusicError(error.message),
  });

  return {
    commitMusicVolume: async (volume: number) => {
      try {
        await volumeMutation.mutateAsync(volume);

        return true;
      } catch {
        /* Error is displayed by MusicNotice. */
        return false;
      }
    },
  };
}
