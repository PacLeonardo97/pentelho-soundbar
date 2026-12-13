import { z } from "zod";

export const voiceTriggerSchema = z
  .object({
    name: z.string().trim().min(2, "Informe um nome com pelo menos 2 caracteres").max(100),
    description: z.string().max(500),
    phrasesText: z
      .string()
      .refine(
        (value) => value.split("\n").some((line) => line.trim()),
        "Informe ao menos uma frase",
      ),
    matchType: z.enum(["exact", "contains", "pattern"]),
    action: z.enum([
      "sound.play",
      "music.play",
      "music.pause",
      "music.resume",
      "music.skip",
      "playback.stop",
      "playback.volume",
      "video.play",
      "video.stop",
      "bot.move",
      "tts.speak",
    ]),
    soundId: z.string(),
    query: z.string(),
    volume: z.number().int().min(0).max(100),
    channelId: z.string(),
    text: z.string(),
    priority: z.number().int().min(0).max(10000),
    cooldownSeconds: z.number().int().min(0).max(86400),
    minConfidence: z.number().min(0).max(1),
    requireWakeWord: z.boolean(),
    permissionsText: z.string(),
    responseTts: z.string().max(500),
    enabled: z.boolean(),
  })
  .superRefine((value, context) => {
    const required =
      value.action === "sound.play"
        ? { field: "soundId" as const, valid: Boolean(value.soundId), message: "Selecione um som" }
        : value.action === "music.play" || value.action === "video.play"
          ? {
              field: "query" as const,
              valid: Boolean(value.query.trim()),
              message: "Informe a busca ou use {query}",
            }
          : value.action === "bot.move"
            ? {
                field: "channelId" as const,
                valid: Boolean(value.channelId),
                message: "Selecione um canal",
              }
            : value.action === "tts.speak"
              ? {
                  field: "text" as const,
                  valid: Boolean(value.text.trim()),
                  message: "Informe o texto",
                }
              : null;

    if (required && !required.valid)
      context.addIssue({ code: "custom", path: [required.field], message: required.message });
  });

export const voiceSettingsSchema = z.object({
  enabled: z.boolean(),
  language: z.string().trim().min(2).max(20),
  recognitionMode: z.enum(["restricted", "free"]),
  wakeWordProvider: z.enum(["vosk", "vosk_kws", "native_kws"]),
  wakeWordModel: z.string().trim().min(1),
  wakeWord: z.string().trim().min(1, "Informe a palavra de ativação").max(100),
  wakeWordSensitivity: z.number().min(0).max(1),
  wakeWordTimeoutSeconds: z.number().int().min(1).max(60),
  sttProvider: z.enum(["vosk", "whisper"]),
  sttModel: z.string().trim().min(1),
  whisperThreads: z.number().int().min(1).max(8),
  ttsEnabled: z.boolean(),
  ttsProvider: z.enum([
    "piper",
    "espeak-ng",
    "elevenlabs",
    "azure_speech",
    "amazon_polly",
    "custom_remote_tts",
  ]),
  ttsModel: z.string().trim().min(1),
  ttsVoice: z.string().trim().min(1),
  ttsSpeed: z.number().min(0.25).max(4),
  ttsVolume: z.number().int().min(0).max(100),
  unrecognizedResponseTts: z.string().max(500),
  vadProvider: z.string().min(1).optional(),
  activationPolicy: z.enum(["isolated", "single_phrase"]).optional(),
  ttsFallbackEnabled: z.boolean().optional(),
  maxConcurrentSessions: z.number().int().min(1).max(32).optional(),
});

export const voiceSimulatorSchema = z.object({
  text: z.string().trim().min(1, "Digite uma frase para simular").max(1000),
});
