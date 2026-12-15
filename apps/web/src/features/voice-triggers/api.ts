import { api } from "../../lib/api";
import type {
  ActionTemplateSpec,
  InstallExternalVoiceModelInput,
  PreviewTtsTemplateResponse,
  StandaloneKwsTestResponse,
  StandaloneSttResponse,
  StandaloneTtsResponse,
  UpdateVoiceProviderConfigInput,
  VoiceEngineProviderHealth,
  VoiceEngineSessionSnapshot,
  VoiceHistoryPage,
  VoiceModelDownloadProgress,
  VoiceModelInfo,
  VoiceProvider,
  VoiceProviderConfig,
  VoiceRecognitionStatus,
  VoiceSettings,
  VoiceSimulationResult,
  VoiceTrigger,
  VoiceTriggerInput,
} from "../../types/voiceTriggers";

export const voiceTriggerApi = {
  list: (signal?: AbortSignal) =>
    api<VoiceTrigger[]>("/voice-triggers", "GET", undefined, { signal }),
  settings: (signal?: AbortSignal) =>
    api<VoiceSettings>("/voice-triggers/settings", "GET", undefined, { signal }),
  status: (signal?: AbortSignal) =>
    api<VoiceRecognitionStatus>("/voice-triggers/status", "GET", undefined, { signal }),
  providers: (signal?: AbortSignal) =>
    api<VoiceProvider[]>("/voice-triggers/providers", "GET", undefined, { signal }),
  engineProviders: (signal?: AbortSignal) =>
    api<VoiceEngineProviderHealth[]>("/voice-triggers/engine/providers", "GET", undefined, {
      signal,
    }),
  getProviderConfig: (
    category: VoiceEngineProviderHealth["category"],
    providerId: string,
    signal?: AbortSignal,
  ) =>
    api<VoiceProviderConfig>(
      `/voice-triggers/engine/providers/${encodeURIComponent(category)}/${encodeURIComponent(providerId)}/config`,
      "GET",
      undefined,
      { signal },
    ),
  saveProviderConfig: (
    category: VoiceEngineProviderHealth["category"],
    providerId: string,
    payload: UpdateVoiceProviderConfigInput,
  ) =>
    api<VoiceProviderConfig>(
      `/voice-triggers/engine/providers/${encodeURIComponent(category)}/${encodeURIComponent(providerId)}/config`,
      "PUT",
      payload,
    ),
  engineSessions: (signal?: AbortSignal) =>
    api<VoiceEngineSessionSnapshot[]>("/voice-triggers/engine/sessions", "GET", undefined, {
      signal,
    }),
  synthesizeStandaloneTts: (payload: {
    text: string;
    provider?: string;
    model?: string;
    voice?: string;
    speed?: number;
  }) => api<StandaloneTtsResponse>("/voice-triggers/engine/tts/synthesize", "POST", payload),
  transcribeStandaloneStt: (payload: {
    audioBase64: string;
    provider?: string;
    model?: string;
    language?: string;
  }) => api<StandaloneSttResponse>("/voice-triggers/engine/stt/transcribe", "POST", payload),
  testStandaloneKws: (payload: {
    audioBase64: string;
    provider?: string;
    wakeWord?: string;
    sensitivity?: number;
    activationPolicy?: "isolated" | "single_phrase";
  }) => api<StandaloneKwsTestResponse>("/voice-triggers/engine/kws/test", "POST", payload),
  templates: (signal?: AbortSignal) =>
    api<ActionTemplateSpec[]>("/voice-triggers/templates", "GET", undefined, { signal }),
  previewTts: (payload: { action: string; template: string; speak: boolean }) =>
    api<PreviewTtsTemplateResponse>("/voice-triggers/tts/preview", "POST", payload),
  models: (signal?: AbortSignal) =>
    api<VoiceModelInfo[]>("/voice-triggers/models", "GET", undefined, { signal }),
  installModel: (modelId: string) =>
    api<VoiceModelDownloadProgress>("/voice-triggers/models/install", "POST", { modelId }),
  installExternalModel: (input: InstallExternalVoiceModelInput) =>
    api<VoiceModelDownloadProgress>("/voice-triggers/models/install-external", "POST", input),
  importKwsModel: (payload: { filename: string; dataBase64: string; wakeWord?: string }) =>
    api<VoiceModelInfo>("/voice-triggers/models/import-kws", "POST", payload),
  previewKwsSample: (id: string, signal?: AbortSignal) =>
    api<{ audioBase64: string }>(
      `/voice-triggers/models/native_kws/${encodeURIComponent(id)}`,
      "GET",
      undefined,
      { signal },
    ),
  cancelModelDownload: (provider: string, id: string) =>
    api<{ ok: true }>("/voice-triggers/models/cancel", "POST", { provider, id }),
  removeModel: (provider: string, id: string) =>
    api<{ ok: true }>(
      `/voice-triggers/models/${encodeURIComponent(provider)}/${encodeURIComponent(id)}`,
      "DELETE",
    ),
  history: (page: number, signal?: AbortSignal) =>
    api<VoiceHistoryPage>(`/voice-triggers/history?page=${page}&limit=10`, "GET", undefined, {
      signal,
    }),
  saveSettings: (settings: VoiceSettings) =>
    api<VoiceSettings>("/voice-triggers/settings", "PATCH", settings),
  create: (trigger: VoiceTriggerInput) => api<VoiceTrigger>("/voice-triggers", "POST", trigger),
  update: (id: string, trigger: VoiceTriggerInput) =>
    api<VoiceTrigger>(`/voice-triggers/${encodeURIComponent(id)}`, "PATCH", trigger),
  setEnabled: (id: string, enabled: boolean) =>
    api<VoiceTrigger>(`/voice-triggers/${encodeURIComponent(id)}`, "PATCH", { enabled }),
  duplicate: (id: string) =>
    api<VoiceTrigger>(`/voice-triggers/${encodeURIComponent(id)}/duplicate`, "POST"),
  remove: (id: string) => api<{ ok: true }>(`/voice-triggers/${encodeURIComponent(id)}`, "DELETE"),
  simulate: (text: string) =>
    api<VoiceSimulationResult>("/voice-triggers/simulate", "POST", { text, dryRun: true }),
};
