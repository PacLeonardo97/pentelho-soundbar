import type { VideoMediaTarget } from "@soundbot/shared";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { create } from "zustand";

import { mediaTargetLabel } from "../../lib/media-target";
import { uploadVideo, videoApi } from "../../lib/video-api";
import { validateVideoUpload } from "../../lib/video-validation";
import { useFeatureUI } from "../../state/feature-ui";
import { useVideoActions } from "./actions";

export function useVideoUpload(defaultTarget: VideoMediaTarget) {
  const actions = useVideoActions(defaultTarget);
  const controller = useRef<AbortController | null>(null);
  const mutation = useMutation({
    mutationKey: ["video-upload"],
    mutationFn: async (value: {
      file: File;
      title: string;
      description: string;
      target: VideoMediaTarget;
    }) => {
      controller.current = new AbortController();
      try {
        validateVideoUpload(value.file);

        const uploaded = await uploadVideo({
          file: value.file,
          title: value.title.trim() || value.file.name.replace(/\.[^.]+$/, ""),
          description: value.description.trim(),
          signal: controller.current.signal,
          onProgress: (progress) => useUploadProgress.setState({ progress }),
        });

        await videoApi.enqueue(uploaded, value.target);

        return { uploaded, target: value.target };
      } finally {
        controller.current = null;
        useUploadProgress.setState({ progress: null });
      }
    },
    onMutate: () => useUploadProgress.setState({ progress: 0 }),
    onError: (error) => useFeatureUI.getState().setVideoError(error.message),
    onSuccess: ({ target }) => {
      useFeatureUI
        .getState()
        .setVideoNotice(`Vídeo enviado e adicionado à fila de ${mediaTargetLabel(target)}.`);
    },
  });
  useEffect(() => () => controller.current?.abort(), []);

  const client = useQueryClient();

  return {
    ...actions,
    uploading: mutation.isPending,
    cancelUpload: () => controller.current?.abort(),
    upload: async (file: File, title: string, description: string, target: VideoMediaTarget) => {
      try {
        await mutation.mutateAsync({ file, title, description, target });
        await Promise.all(
          ["/videos", "/videos/search", "/queue", "/videos/queue", "/videos/player"].map((key) =>
            client.invalidateQueries({ queryKey: [key] }),
          ),
        );

        return true;
      } catch {
        return false;
      }
    },
  };
}

export const useUploadProgress = create<{ progress: number | null }>(() => ({ progress: null }));
