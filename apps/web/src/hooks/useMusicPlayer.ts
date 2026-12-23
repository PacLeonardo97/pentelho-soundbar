import type { MediaTarget } from "@soundbot/shared";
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
export function useMusicPlayer(target?: MediaTarget) {
  const status = useApi<PlaybackStatus>("/playback/status", metadata);
  const { queue } = useMediaQueue(target);
  const actions = useMusicActions(target);

  return {
    ...actions,
    status: status.data,
    queue,
    seek: (seconds: string) =>
      actions.control("seek", { positionMs: Math.floor(Number(seconds) * 1000) }),
  };
}

export type MusicPlayerModel = ReturnType<typeof useMusicPlayer>;

export function useMusicVolume(target: MediaTarget = "teamspeak") {
  const client = useQueryClient();
  const volumeMutation = useMutation({
    mutationFn: (volume: number) =>
      api<{ volume: number; target: MediaTarget }>("/music/volume", "POST", { volume, target }),
    onSuccess: (result) =>
      client.setQueryData<PlaybackStatus>(["/playback/status"], (old) =>
        old
          ? {
              ...old,
              musicVolume: target === "teamspeak" ? result.volume : old.musicVolume,
              musicVolumes: {
                teamspeak: old.musicVolumes?.teamspeak ?? old.musicVolume,
                discord: old.musicVolumes?.discord ?? old.musicVolume,
                web: old.musicVolumes?.web ?? old.musicVolume,
                [target]: result.volume,
              },
            }
          : old,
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

export function useSoundboardVolume(target: MediaTarget = "teamspeak") {
  const client = useQueryClient();
  const volumeMutation = useMutation({
    mutationFn: (volume: number) =>
      api<{ volume: number; target: MediaTarget }>("/playback/volume", "POST", { volume, target }),
    onSuccess: (result) =>
      client.setQueryData<PlaybackStatus>(["/playback/status"], (old) =>
        old
          ? {
              ...old,
              volume: target === "teamspeak" ? result.volume : old.volume,
              soundVolumes: {
                teamspeak: old.soundVolumes?.teamspeak ?? old.volume ?? 50,
                discord: old.soundVolumes?.discord ?? old.volume ?? 50,
                web: old.soundVolumes?.web ?? old.volume ?? 50,
                [target]: result.volume,
              },
            }
          : old,
      ),
    onError: (error) => useFeatureUI.getState().setMusicError(error.message),
  });

  return {
    commitSoundboardVolume: async (volume: number) => {
      try {
        await volumeMutation.mutateAsync(volume);

        return true;
      } catch {
        return false;
      }
    },
  };
}
