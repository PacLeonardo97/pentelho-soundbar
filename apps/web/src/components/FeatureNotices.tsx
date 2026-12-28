import { useQueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

import { sanitizeTechnicalError } from "../lib/error-display";
import { useFeatureUI } from "../state/feature-ui";
import { Alert } from "./ui";
function useRequestError(scope: "music" | "video") {
  const client = useQueryClient();

  return useSyncExternalStore(
    (listener) => client.getQueryCache().subscribe(listener),
    () =>
      client
        .getQueryCache()
        .findAll({ type: "active" })
        .find(
          (query) =>
            (scope === "video"
              ? String(query.queryKey[0]).startsWith("/videos")
              : /^\/(music|playback)/.test(String(query.queryKey[0]))) && query.state.error,
        )?.state.error?.message ?? "",
    () => "",
  );
}

export function MusicNotice() {
  const error = useFeatureUI((s) => s.musicError);
  const requestError = useRequestError("music");
  const message = error || requestError;

  return message ? <Alert>{sanitizeTechnicalError(message)}</Alert> : null;
}

export function VideoNotices() {
  const error = useFeatureUI((s) => s.videoError);
  const notice = useFeatureUI((s) => s.videoNotice);
  const requestError = useRequestError("video");
  const message = error || requestError;

  return (
    <>
      {message && <Alert>{sanitizeTechnicalError(message)}</Alert>}
      {notice && <Alert tone="success">{notice}</Alert>}
    </>
  );
}
