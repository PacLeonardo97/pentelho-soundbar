import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { create } from "zustand";

import { uploadVideo } from "../../lib/video-api";
import { validateVideoUpload } from "../../lib/video-validation";
import { useFeatureUI } from "../../state/feature-ui";
import { useVideoActions } from "./actions";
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
    uploading: mutation.isPending,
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

export const useUploadProgress = create<{ progress: number | null }>(() => ({ progress: null }));
