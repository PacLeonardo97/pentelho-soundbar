import type { Sound } from "@soundbot/shared";

import type {
  VoiceAction,
  VoiceTrigger,
  VoiceTriggerInput,
} from "../../types/voiceTriggers";

export const voiceActions: Array<{
  value: VoiceAction;
  label: string;
  parameter?: "soundId" | "query" | "volume" | "videoId" | "channelId" | "text";
}> = [
  { value: "sound.play", label: "Reproduzir som do Soundboard", parameter: "soundId" },
  { value: "music.play", label: "Pesquisar e reproduzir música", parameter: "query" },
  { value: "music.pause", label: "Pausar música" },
  { value: "music.resume", label: "Retomar música" },
  { value: "music.skip", label: "Pular música" },
  { value: "playback.stop", label: "Parar reprodução" },
  { value: "playback.volume", label: "Alterar volume", parameter: "volume" },
  { value: "video.play", label: "Reproduzir vídeo", parameter: "query" },
  { value: "video.stop", label: "Parar vídeo" },
  { value: "bot.move", label: "Mover o bot para um canal", parameter: "channelId" },
  { value: "tts.speak", label: "Falar um texto usando TTS", parameter: "text" },
];

export const voiceActionLabels = Object.fromEntries(
  voiceActions.map((action) => [action.value, action.label]),
) as Record<VoiceAction, string>;

export type VoiceTriggerFormValues = {
  name: string;
  description: string;
  phrasesText: string;
  matchType: VoiceTrigger["matchType"];
  action: VoiceAction;
  soundId: string;
  query: string;
  volume: number;
  channelId: string;
  text: string;
  priority: number;
  cooldownSeconds: number;
  minConfidence: number;
  requireWakeWord: boolean;
  permissionsText: string;
  responseTts: string;
  enabled: boolean;
};

export const emptyVoiceTrigger: VoiceTriggerFormValues = {
  name: "",
  description: "",
  phrasesText: "",
  matchType: "contains",
  action: "sound.play",
  soundId: "",
  query: "",
  volume: 50,
  channelId: "",
  text: "",
  priority: 100,
  cooldownSeconds: 5,
  minConfidence: 0.75,
  requireWakeWord: true,
  permissionsText: "admin",
  responseTts: "",
  enabled: true,
};

export function voiceTriggerToForm(trigger: VoiceTrigger): VoiceTriggerFormValues {
  return {
    name: trigger.name,
    description: trigger.description,
    phrasesText: trigger.phrases.join("\n"),
    matchType: trigger.matchType,
    action: trigger.action,
    soundId: trigger.parameters.soundId?.toString() ?? "",
    query: trigger.parameters.query ?? "",
    volume: trigger.parameters.volume ?? 50,
    channelId: trigger.parameters.channelId ?? "",
    text: trigger.parameters.text ?? "",
    priority: trigger.priority,
    cooldownSeconds: trigger.cooldownSeconds,
    minConfidence: trigger.minConfidence,
    requireWakeWord: trigger.requireWakeWord,
    permissionsText: trigger.permissions.join("\n"),
    responseTts: trigger.responseTts,
    enabled: trigger.enabled,
  };
}

const lines = (value: string) =>
  value
    .split(/\n/)
    .map((line) => line.trim())
    .filter(Boolean);

export function voiceTriggerInput(value: VoiceTriggerFormValues): VoiceTriggerInput {
  const definition = voiceActions.find((item) => item.value === value.action);
  const parameters: VoiceTriggerInput["parameters"] = {};

  if (definition?.parameter === "soundId") parameters.soundId = Number(value.soundId);
  if (definition?.parameter === "query") parameters.query = value.query.trim();
  if (definition?.parameter === "volume") parameters.volume = value.volume;
  if (definition?.parameter === "channelId") parameters.channelId = value.channelId;
  if (definition?.parameter === "text") parameters.text = value.text.trim();

  return {
    name: value.name.trim(),
    description: value.description.trim(),
    phrases: lines(value.phrasesText),
    matchType: value.matchType,
    action: value.action,
    parameters,
    priority: value.priority,
    cooldownSeconds: value.cooldownSeconds,
    minConfidence: value.minConfidence,
    requireWakeWord: value.requireWakeWord,
    permissions: lines(value.permissionsText),
    responseTts: value.responseTts.trim(),
    enabled: value.enabled,
  };
}

export function voiceSoundOptions(sounds: Sound[]) {
  return sounds.map((sound) => ({ value: String(sound.id), label: sound.name }));
}
