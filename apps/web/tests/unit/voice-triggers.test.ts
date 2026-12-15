import { describe, expect, it } from "vitest";

import { voiceTriggerApi } from "../../src/features/voice-triggers/api";
import { emptyVoiceTrigger, voiceTriggerInput } from "../../src/features/voice-triggers/model";
import { voiceTriggerSchema } from "../../src/features/voice-triggers/schema";
import { mayMockRequest } from "../../src/lib/api-policy";
import { createVoiceTriggerMock } from "../../src/mocks/voiceTriggerMock";

describe("voice triggers contracts, validation, and development mock", () => {
  it("development mocks support Voice Trigger and other resource writes", () => {
    expect(mayMockRequest("/voice-triggers", "POST")).toBe(true);
    expect(mayMockRequest("/voice-triggers/voice-1", "PATCH")).toBe(true);
    expect(mayMockRequest("/voice-triggers/voice-1", "DELETE")).toBe(true);
    expect(mayMockRequest("/voice-triggers/simulate", "POST")).toBe(true);
    expect(mayMockRequest("/settings", "PATCH")).toBe(true);
    expect(mayMockRequest("/music/queue", "POST")).toBe(true);
    expect(mayMockRequest("/videos/queue", "POST")).toBe(true);
  });

  it("voice mock creates, duplicates, disables, updates and deletes triggers", () => {
    const mock = createVoiceTriggerMock();
    const initial = mock.handle("/voice-triggers", "GET") as Array<{ id: string }>;
    const input = voiceTriggerInput({
      ...emptyVoiceTrigger,
      name: "Abrir apresentação",
      phrasesText: "abre o vídeo {query}",
      matchType: "pattern",
      action: "video.play",
      query: "{query}",
    });
    const created = mock.handle("/voice-triggers", "POST", input) as {
      id: string;
      name: string;
      action: string;
      parameters: Record<string, unknown>;
    };
    expect(created.action).toBe("video.play");
    expect(created.parameters).toEqual({ query: "{query}" });

    const duplicate = mock.handle(`/voice-triggers/${created.id}/duplicate`, "POST") as {
      id: string;
      enabled: boolean;
      name: string;
    };
    expect(duplicate.enabled).toBe(false);
    expect(duplicate.name).toBe("Abrir apresentação (cópia)");
    expect(duplicate.id).not.toBe(created.id);

    const disabled = mock.handle(`/voice-triggers/${created.id}`, "PATCH", {
      enabled: false,
    }) as { enabled: boolean; name: string };
    expect(disabled.enabled).toBe(false);
    expect(disabled.name).toBe(created.name);

    mock.handle(`/voice-triggers/${created.id}`, "DELETE");

    const after = mock.handle("/voice-triggers", "GET") as Array<{ id: string }>;
    expect(after).toHaveLength(initial.length + 1);
    expect(after.some((trigger) => trigger.id === created.id)).toBe(false);
  });

  it("voice settings start disabled by default using offline Vosk restricted grammar", () => {
    const mock = createVoiceTriggerMock();
    const settings = mock.handle("/voice-triggers/settings", "GET") as {
      enabled: boolean;
      recognitionMode: string;
      sttProvider: string;
      sttModel: string;
    };
    expect(settings.enabled).toBe(false);
    expect(settings.recognitionMode).toBe("restricted");
    expect(settings.sttProvider).toBe("vosk");
    expect(settings.sttModel).toBe("vosk-model-small-pt-0.3");
    expect((mock.handle("/voice-triggers/status", "GET") as { state: string }).state).toBe(
      "disabled",
    );
  });

  it("text simulator extracts dynamic parameters and records metadata without full speech", () => {
    const mock = createVoiceTriggerMock();
    mock.handle("/voice-triggers/settings", "PATCH", { enabled: true });

    const result = mock.handle("/voice-triggers/simulate", "POST", {
      text: "Pentelho, toca a música Daft Punk",
      dryRun: true,
    }) as {
      recognized: boolean;
      matchedTrigger: { name: string };
      parameters: Record<string, unknown>;
      responseTts: string;
      simulation: boolean;
    };
    expect(result.recognized).toBe(true);
    expect(result.matchedTrigger.name).toBe("Tocar música");
    expect(result.parameters).toEqual({ query: "daft punk" });
    expect(result.responseTts).toBe("Tocando daft punk");
    expect(result.simulation).toBe(true);

    const history = mock.handle("/voice-triggers/history?page=1&limit=10", "GET") as {
      data: Array<{ status: string; phraseMatched: string }>;
      meta: { page: number; limit: number };
    };
    expect(history.data[0].status).toBe("simulated");
    expect(history.data[0].phraseMatched).toBe("toca a música {query}");
    expect(JSON.stringify(history).includes("Daft Punk")).toBe(false);
    expect(history.meta.page).toBe(1);
    expect(history.meta.limit).toBe(10);
  });

  it("voice simulator honors wake word and disabled global recognition", () => {
    const mock = createVoiceTriggerMock();
    mock.handle("/voice-triggers/settings", "PATCH", { enabled: true });

    const missingWakeWord = mock.handle("/voice-triggers/simulate", "POST", {
      text: "pausa a música",
      dryRun: true,
    }) as { recognized: boolean };
    expect(missingWakeWord.recognized).toBe(false);

    mock.handle("/voice-triggers/settings", "PATCH", { enabled: false });

    const disabled = mock.handle("/voice-triggers/simulate", "POST", {
      text: "Pentelho, pausa a música",
      dryRun: true,
    }) as { recognized: boolean };
    expect(disabled.recognized).toBe(false);
    expect((mock.handle("/voice-triggers/status", "GET") as { state: string }).state).toBe(
      "disabled",
    );
  });

  it("action conversion keeps only parameters accepted by the selected action", () => {
    const value = {
      ...emptyVoiceTrigger,
      name: "Volume",
      phrasesText: "volume {query}",
      action: "playback.volume" as const,
      soundId: "1",
      query: "não enviar",
      channelId: "canal",
      text: "não enviar",
      volume: 35,
    };
    const input = voiceTriggerInput(value);
    expect(input.parameters).toEqual({ volume: 35 });
    expect(voiceTriggerSchema.safeParse(value).success).toBe(true);
    expect(voiceTriggerApi).toBeDefined();
  });

  it("voice trigger validation requires the selected action parameter", () => {
    const invalid = voiceTriggerSchema.safeParse({
      ...emptyVoiceTrigger,
      name: "Som",
      phrasesText: "toca",
      action: "sound.play",
      soundId: "",
    });
    expect(invalid.success).toBe(false);
    if (!invalid.success) {
      expect(invalid.error.issues.some((issue) => issue.path[0] === "soundId")).toBe(true);
    }
  });
});
