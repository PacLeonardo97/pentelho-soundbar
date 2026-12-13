import type { VoiceDiagnostic } from "./voiceDiagnostic";
export type VoiceMatchType = "exact" | "contains" | "pattern";

export type VoiceAction =
  | "sound.play"
  | "music.play"
  | "music.pause"
  | "music.resume"
  | "music.skip"
  | "playback.stop"
  | "playback.volume"
  | "video.play"
  | "video.stop"
  | "bot.move"
  | "tts.speak";

export type VoiceActionParameters = {
  soundId?: number;
  query?: string;
  volume?: number;
  videoId?: string;
  channelId?: string;
  text?: string;
};

export type VoiceTrigger = {
  id: string;
  name: string;
  description: string;
  phrases: string[];
  matchType: VoiceMatchType;
  action: VoiceAction;
  parameters: VoiceActionParameters;
  priority: number;
  cooldownSeconds: number;
  minConfidence: number;
  requireWakeWord: boolean;
  permissions: string[];
  responseTts: string;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
};

export type VoiceTriggerInput = Omit<VoiceTrigger, "id" | "createdAt" | "updatedAt">;

export type VoiceRecognitionMode = "restricted" | "free";

export type VoiceSettings = {
  enabled: boolean;
  language: string;
  recognitionMode: VoiceRecognitionMode;
  wakeWordProvider: string;
  wakeWordModel: string;
  wakeWord: string;
  wakeWordSensitivity: number;
  wakeWordTimeoutSeconds: number;
  sttProvider: string;
  sttModel: string;
  whisperThreads: number;
  ttsEnabled: boolean;
  ttsProvider: string;
  ttsModel: string;
  ttsVoice: string;
  ttsSpeed: number;
  ttsVolume: number;
  unrecognizedResponseTts: string;
  vadProvider?: string;
  activationPolicy?: "isolated" | "single_phrase";
  ttsFallbackEnabled?: boolean;
  maxConcurrentSessions?: number;
};

export type VoiceEngineProviderHealth = {
  diagnostic?: VoiceDiagnostic | null;
  providerId: string;
  displayName: string;
  category: "vad" | "kws" | "stt" | "tts";
  state:
    | "registered"
    | "configured"
    | "initialized"
    | "operational"
    | "unavailable"
    | "recovering"
    | "failed";
  capabilities: {
    offline: boolean;
    streaming: boolean;
    supportsCustomModels: boolean;
    commercialOptIn: boolean;
    languages: string[];
    sampleRatesHz: number[];
  };
  latencyMs: number | null;
  detail: string | null;
  lastError: string | null;
};

export type VoiceEngineSessionSnapshot = {
  sessionId: string;
  correlationId: string;
  state:
    | "idle"
    | "wake_detected"
    | "acknowledging"
    | "listening_command"
    | "transcribing"
    | "executing"
    | "cooldown";
  selectedSttProvider: string;
  executedCommands: number;
};

export type StandaloneTtsResponse = {
  fallbackUsed?: boolean;
  diagnostic?: VoiceDiagnostic | null;
  provider: string;
  latencyMs: number;
  audioBase64: string;
  mimeType: string;
};

export type StandaloneSttResponse = {
  provider: string;
  model: string;
  text: string;
  confidence: number | null;
  latencyMs: number;
  inputSampleRateHz: number;
  durationMs: number;
};

export type StandaloneKwsTestResponse = {
  detected: boolean;
  providerId: string;
  wakeWord: string;
  score: number | null;
  latencyMs: number;
  trailingCommandText: string | null;
  durationMs: number;
};

export type VoiceProviderConfig = {
  category: "vad" | "kws" | "stt" | "tts";
  providerId: string;
  enabled: boolean;
  endpointUrl: string;
  region: string | null;
  voiceId: string | null;
  timeoutMs: number;
  hasApiKey: boolean;
  updatedAt: string | null;
};

export type UpdateVoiceProviderConfigInput = {
  enabled: boolean;
  endpointUrl: string;
  apiKey?: string;
  clearApiKey?: boolean;
  region?: string;
  voiceId?: string;
  timeoutMs: number;
};

export type ActionTemplateSpec = {
  action: VoiceAction;
  defaultTemplate: string;
  variables: string[];
  examplePreview: string;
  exampleContext: Record<string, string | number | undefined>;
};

export type PreviewTtsTemplateResponse = {
  diagnostic?: VoiceDiagnostic | null;
  fallbackProvider?: string | null;
  renderedText: string;
  spoken: boolean;
  message: string;
};

export type VoiceModelDownloadProgress = {
  diagnostic?: VoiceDiagnostic | null;
  id: string;
  name: string;
  provider: "vosk" | "piper" | "espeak-ng" | string;
  kind: "stt" | "tts" | string;
  status: "resolving" | "downloading" | "extracting" | "completed" | "error";
  percent: number;
  downloadedBytes: number;
  totalBytes: number | null;
  stage: string;
  error: string | null;
};

export type InstallExternalVoiceModelInput = {
  provider: "piper" | "vosk";
  url: string;
  configUrl?: string;
  modelId?: string;
};

export type VoiceModelInfo = {
  id: string;
  name: string;
  provider: "vosk" | "whisper" | "piper" | "espeak-ng" | string;
  kind: "stt" | "tts" | string;
  language: string;
  description: string;
  sizeLabel: string;
  installed: boolean;
  removable: boolean;
  active?: boolean;
  loaded?: boolean;
  download?: VoiceModelDownloadProgress;
  validationError?: string;
};

export type VoiceRecognitionStatus = {
  state: "listening" | "disabled" | "degraded" | "unavailable";
  detail: string;
  lastRecognizedAt: string | null;
  simulation?: boolean;
};

export type VoiceProvider = {
  id: string;
  name: string;
  kind: "stt" | "tts";
  available: boolean;
  latencyMs: number | null;
  error: string | null;
};

export type VoiceSimulationResult = {
  recognized: boolean;
  matchedTrigger: { id: string; name: string; action: VoiceAction } | null;
  phraseMatched: string | null;
  parameters: VoiceActionParameters;
  confidence: number;
  responseTts: string | null;
  message: string;
  simulation?: boolean;
};

export type VoiceHistoryEntry = {
  id: string;
  triggerId: string | null;
  triggerName: string;
  phraseMatched: string;
  spokenText?: string | null;
  action: VoiceAction | null;
  status: "simulated" | "completed" | "error" | "ignored";
  confidence: number;
  latencyMs: number;
  executedAt: string;
  error: string | null;
};

export type VoiceHistoryPage = {
  data: VoiceHistoryEntry[];
  meta: {
    page: number;
    limit: number;
    total: number;
    totalPages: number;
    hasNextPage: boolean;
    hasPreviousPage: boolean;
  };
};
