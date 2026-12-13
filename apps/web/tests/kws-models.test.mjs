import assert from "node:assert/strict";
import { test } from "node:test";

import { groupKwsModels, kwsWord } from "../src/features/voice-triggers/kws-models.ts";

test("native KWS groups new phrases and legacy filenames without changing sample IDs", () => {
  assert.equal(kwsWord("pentelho_1.wav"), "pentelho");
  assert.equal(kwsWord("pentelho-other.wav"), "pentelho");
  assert.equal(kwsWord("ola_pentelho__sample.wav"), "ola pentelho");

  const model = (id, provider = "native_kws", installed = true) => ({ id, provider, installed });
  const groups = groupKwsModels([
    model("pentelho_1.wav"),
    model("pentelho__uuid.wav"),
    model("ola_pentelho__uuid.wav"),
    model("uninstalled.wav", "native_kws", false),
    model("whisper", "whisper"),
  ]);
  assert.deepEqual(
    groups.map(({ word, samples }) => [word, samples.map((s) => s.id)]),
    [
      ["pentelho", ["pentelho_1.wav", "pentelho__uuid.wav"]],
      ["ola pentelho", ["ola_pentelho__uuid.wav"]],
    ],
  );
});

test("development KWS mock preserves import, preview and individual deletion contracts", async () => {
  const { createVoiceTriggerMock } = await import("../src/mocks/voiceTriggerMock.ts");
  const mock = createVoiceTriggerMock();
  const sample = mock.handle("/voice-triggers/models/import-kws", "POST", {
    filename: "recording.wav",
    wakeWord: "Olá Pentelho",
    dataBase64: "UklGRg==",
  });
  assert.match(sample.id, /^ola_pentelho__.+\.wav$/);
  assert.equal(sample.kind, "kws");
  assert.match(sample.description, /simulada/);

  const uri = `/voice-triggers/models/native_kws/${sample.id}`;
  assert.deepEqual(mock.handle(uri, "GET"), { audioBase64: "UklGRg==" });
  assert.deepEqual(mock.handle(uri, "DELETE"), { ok: true });
  assert.throws(() => mock.handle(uri, "GET"), /não encontrada/);
});

test("model WebSocket updates refresh KWS availability without invalidating unrelated state", async () => {
  const { QueryClient } = await import("@tanstack/react-query");
  const { applyPlaybackMessage } = await import("../src/lib/playback-events.ts");
  const client = new QueryClient();
  const keys = [
    "/voice-triggers/models",
    "/voice-triggers/providers",
    "/voice-triggers/engine/providers",
    "/voice-triggers/status",
  ];

  for (const key of [...keys, "/playback/status"]) client.setQueryData([key], []);

  const previous = client.getQueryData(["/voice-triggers/models"]);
  applyPlaybackMessage(
    client,
    JSON.stringify({
      type: "voice_triggers.models.updated",
      payload: { provider: "native_kws", id: "pentelho__sample.wav" },
    }),
  );

  for (const key of keys) assert.equal(client.getQueryState([key]).isInvalidated, true);
  assert.equal(client.getQueryState(["/playback/status"]).isInvalidated, false);
  assert.equal(client.getQueryData(["/voice-triggers/models"]), previous);
  client.clear();
});
