import type { VideoMediaTarget } from "@soundbot/shared";
import { useSelector } from "@tanstack/react-form";
import { useCallback, useEffect } from "react";
import { useSearchParams } from "react-router-dom";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { isYouTubeUrl } from "../../lib/video-validation";
import { useFeatureUI } from "../../state/feature-ui";
import type { VideoSearchProvider } from "../../types/video";
import { useVideoActions } from "./actions";
import { useVideoResults } from "./queries";
export function useVideoSearch(target: VideoMediaTarget) {
  const [params, setParams] = useSearchParams();
  const actions = useVideoActions(target);
  const results = useVideoResults(target);
  const form = useAppForm({
    defaultValues: {
      query: params.get("q") ?? "",
      provider: (params.get("provider") === "youtube" ? "youtube" : "local") as VideoSearchProvider,
    },
    validators: {
      onSubmit: z.object({
        query: z.string().trim().min(1),
        provider: z.enum(["local", "youtube"]),
      }),
    },
    onSubmit: () => {
      find();
    },
  });
  const query = useSelector(form.store, (s) => s.values.query);
  const provider = useSelector(form.store, (s) => s.values.provider);
  const find = useCallback(() => {
    const value = form.state.values;
    setParams(
      (current) => {
        const updated = new URLSearchParams(current);
        if (value.query.trim()) updated.set("q", value.query.trim());
        else updated.delete("q");
        updated.set("provider", value.provider);
        updated.delete("searchPage");

        return updated;
      },
      { replace: true },
    );
  }, [form, setParams]);

  useEffect(() => {
    if (
      query.trim() === (params.get("q") ?? "") &&
      provider === (params.get("provider") ?? "local")
    )
      return;

    const timer = window.setTimeout(find, 450);

    return () => window.clearTimeout(timer);
  }, [query, provider, find, params]);

  return {
    ...actions,
    form,
    query,
    provider,
    results: results.results,
    find,
    submitUrl: () => {
      if (!isYouTubeUrl(query.trim())) {
        useFeatureUI.getState().setVideoError("Informe uma URL válida de vídeo do YouTube.");

        return;
      }

      return actions.enqueue({
        id: query.trim(),
        provider: "youtube",
        title: "Vídeo do YouTube",
        sourceUrl: query.trim(),
      });
    },
  };
}
