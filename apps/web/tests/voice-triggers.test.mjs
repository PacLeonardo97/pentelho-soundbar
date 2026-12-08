import assert from "node:assert/strict";
import { test } from "node:test";

import { voiceTriggerApi } from "../src/features/voice-triggers/api.ts";
import { emptyVoiceTrigger, voiceTriggerInput } from "../src/features/voice-triggers/model.ts";
import { voiceTriggerSchema } from "../src/features/voice-triggers/schema.ts";
import { mayMockRequest } from "../src/lib/api-policy.ts";
import { createVoiceTriggerMock } from "../src/mocks/voiceTriggerMock.ts";

test("mock fallback allows Voice Trigger development writes without opening unrelated mutations", () => {
  assert.equal(mayMockRequest("/voice-triggers", "POST"), true);
  assert.equal(mayMockRequest("/voice-triggers/voice-1", "PATCH"), true);
  assert.equal(mayMockRequest("/voice-triggers/voice-1", "DELETE"), true);
  assert.equal(mayMockRequest("/voice-triggers/simulate", "POST"), true);
  assert.equal(mayMockRequest("/settings", "PATCH"), false);
  assert.equal(mayMockRequest("/music/queue", "POST"), false);
  assert.equal(mayMockRequest("/videos/queue", "POST"), false);
});

test("voice mock creates, duplicates, disables, updates and deletes triggers", () => {
  const mock = createVoiceTriggerMock();
  const initial = mock.handle("/voice-triggers", "GET");
  const input = voiceTriggerInput({
    ...emptyVoiceTrigger,
    name: "Abrir apresentação",
    phrasesText: "abre o vídeo {query}",
    matchType: "pattern",
    action: "video.play",
    query: "{query}",
  });
  const created = mock.handle("/voice-triggers", "POST", input);
  assert.equal(created.action, "video.play");
  assert.deepEqual(created.parameters, { query: "{query}" });

  const duplicate = mock.handle(`/voice-triggers/${created.id}/duplicate`, "POST");
  assert.equal(duplicate.enabled, false);
  assert.equal(duplicate.name, "Abrir apresentação (cópia)");
  assert.notEqual(duplicate.id, created.id);

  const disabled = mock.handle(`/voice-triggers/${created.id}`, "PATCH", { enabled: false });
  assert.equal(disabled.enabled, false);
  assert.equal(disabled.name, created.name);

  mock.handle(`/voice-triggers/${created.id}`, "DELETE");

  const after = mock.handle("/voice-triggers", "GET");
  assert.equal(after.length, initial.length + 1);
  assert.equal(
    after.some((trigger) => trigger.id === created.id),
    false,
  );
});

test("voice settings start disabled by default using offline Vosk restricted grammar", () => {
  const mock = createVoiceTriggerMock();
  const settings = mock.handle("/voice-triggers/settings", "GET");
  assert.equal(settings.enabled, false);
  assert.equal(settings.recognitionMode, "restricted");
  assert.equal(settings.sttProvider, "vosk");
  assert.equal(settings.sttModel, "vosk-model-small-pt-0.3");
  assert.equal(mock.handle("/voice-triggers/status", "GET").state, "disabled");
});

test("text simulator extracts dynamic parameters and records metadata without full speech", () => {
  const mock = createVoiceTriggerMock();
  mock.handle("/voice-triggers/settings", "PATCH", { enabled: true });

  const result = mock.handle("/voice-triggers/simulate", "POST", {
    text: "Pentelho, toca a música Daft Punk",
    dryRun: true,
  });
  assert.equal(result.recognized, true);
  assert.equal(result.matchedTrigger.name, "Tocar música");
  assert.deepEqual(result.parameters, { query: "daft punk" });
  assert.equal(result.responseTts, "Tocando daft punk");
  assert.equal(result.simulation, true);

  const history = mock.handle("/voice-triggers/history?page=1&limit=10", "GET");
  assert.equal(history.data[0].status, "simulated");
  assert.equal(history.data[0].phraseMatched, "toca a música {query}");
  assert.equal(JSON.stringify(history).includes("Daft Punk"), false);
  assert.equal(history.meta.page, 1);
  assert.equal(history.meta.limit, 10);
});

test("voice simulator honors wake word and disabled global recognition", () => {
  const mock = createVoiceTriggerMock();
  mock.handle("/voice-triggers/settings", "PATCH", { enabled: true });

  const missingWakeWord = mock.handle("/voice-triggers/simulate", "POST", {
    text: "pausa a música",
    dryRun: true,
  });
  assert.equal(missingWakeWord.recognized, false);

  mock.handle("/voice-triggers/settings", "PATCH", { enabled: false });

  const disabled = mock.handle("/voice-triggers/simulate", "POST", {
    text: "Pentelho, pausa a música",
    dryRun: true,
  });
  assert.equal(disabled.recognized, false);
  assert.equal(mock.handle("/voice-triggers/status", "GET").state, "disabled");
});

test("action conversion keeps only parameters accepted by the selected action", () => {
  const value = {
    ...emptyVoiceTrigger,
    name: "Volume",
    phrasesText: "volume {query}",
    action: "playback.volume",
    soundId: "1",
    query: "não enviar",
    channelId: "canal",
    text: "não enviar",
    volume: 35,
  };
  const input = voiceTriggerInput(value);
  assert.deepEqual(input.parameters, { volume: 35 });
  assert.deepEqual(voiceTriggerSchema.safeParse(value).success, true);
  assert.deepEqual(voiceTriggerApi !== undefined, true);
});

test("voice trigger validation requires the selected action parameter", () => {
  const invalid = voiceTriggerSchema.safeParse({
    ...emptyVoiceTrigger,
    name: "Som",
    phrasesText: "toca",
    action: "sound.play",
    soundId: "",
  });
  assert.equal(invalid.success, false);
  assert.equal(
    invalid.error.issues.some((issue) => issue.path[0] === "soundId"),
    true,
  );
});
