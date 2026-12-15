import { create } from "zustand";

import { readVoiceDiagnostic } from "../types/voiceDiagnostic";
import type { VoiceModelDownloadProgress } from "../types/voiceTriggers";

export const voiceModelDownloadKey = (provider: string, id: string) => `${provider}:${id}`;

type VoiceModelDownloadsState = {
  byKey: Record<string, VoiceModelDownloadProgress>;
  upsert: (progress: VoiceModelDownloadProgress) => void;
  clear: (provider: string, id: string) => void;
};

export const useVoiceModelDownloads = create<VoiceModelDownloadsState>((set) => ({
  byKey: {},
  upsert: (progress) =>
    set((state) => {
      const key = voiceModelDownloadKey(progress.provider, progress.id);

      return { byKey: { ...state.byKey, [key]: progress } };
    }),
  clear: (provider, id) =>
    set((state) => {
      const key = voiceModelDownloadKey(provider, id);
      if (!(key in state.byKey)) return state;

      const next = { ...state.byKey };
      delete next[key];

      return { byKey: next };
    }),
}));

export function applyVoiceModelProgress(payload: unknown) {
  if (!payload || typeof payload !== "object") return;

  const data = payload as Partial<VoiceModelDownloadProgress>;
  if (
    typeof data.id !== "string" ||
    typeof data.provider !== "string" ||
    typeof data.status !== "string"
  )
    return;

  if (data.status === "completed") {
    useVoiceModelDownloads.getState().clear(data.provider, data.id);

    return;
  }

  useVoiceModelDownloads.getState().upsert({
    id: data.id,
    name: typeof data.name === "string" ? data.name : data.id,
    provider: data.provider,
    kind: typeof data.kind === "string" ? data.kind : data.provider === "vosk" ? "stt" : "tts",
    status: data.status,
    percent: typeof data.percent === "number" ? data.percent : 0,
    downloadedBytes: typeof data.downloadedBytes === "number" ? data.downloadedBytes : 0,
    totalBytes: typeof data.totalBytes === "number" ? data.totalBytes : null,
    stage: typeof data.stage === "string" ? data.stage : "",
    diagnostic: readVoiceDiagnostic(data.diagnostic),
    error: typeof data.error === "string" ? data.error : null,
  });
}
