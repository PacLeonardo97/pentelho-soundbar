import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import { groupKwsModels, kwsWord } from "../../src/features/voice-triggers/kws-models";
import { applyPlaybackMessage } from "../../src/lib/playback-events";
import { createVoiceTriggerMock } from "../../src/mocks/voiceTriggerMock";
import type { VoiceModelInfo } from "../../src/types/voiceTriggers";

describe("KWS models grouping, mock contracts, and WebSocket invalidation", () => {
  it("native KWS groups new phrases and legacy filenames without changing sample IDs", () => {
    expect(kwsWord("pentelho_1.wav")).toBe("pentelho");
    expect(kwsWord("pentelho-other.wav")).toBe("pentelho");
    expect(kwsWord("ola_pentelho__sample.wav")).toBe("ola pentelho");

    const model = (id: string, provider = "native_kws", installed = true): VoiceModelInfo => ({
      id,
      name: id,
      provider,
      kind: "kws",
      language: "pt-BR",
      description: "",
      sizeLabel: "10 KB",
      installed,
      removable: true,
    });
    const groups = groupKwsModels([
      model("pentelho_1.wav"),
      model("pentelho__uuid.wav"),
      model("ola_pentelho__uuid.wav"),
      model("uninstalled.wav", "native_kws", false),
      model("whisper", "whisper"),
    ]);
    expect(groups.map(({ word, samples }) => [word, samples.map((s) => s.id)])).toEqual([
      ["pentelho", ["pentelho_1.wav", "pentelho__uuid.wav"]],
      ["ola pentelho", ["ola_pentelho__uuid.wav"]],
    ]);
  });

  it("development KWS mock preserves import, preview and individual deletion contracts", () => {
    const mock = createVoiceTriggerMock();
    const sample = mock.handle("/voice-triggers/models/import-kws", "POST", {
      filename: "recording.wav",
      wakeWord: "Olá Pentelho",
      dataBase64: "UklGRg==",
    }) as { id: string; kind: string; description: string };
    expect(sample.id).toMatch(/^ola_pentelho__.+\.wav$/);
    expect(sample.kind).toBe("kws");
    expect(sample.description).toMatch(/simulada/);

    const uri = `/voice-triggers/models/native_kws/${sample.id}`;
    expect(mock.handle(uri, "GET")).toEqual({ audioBase64: "UklGRg==" });
    expect(mock.handle(uri, "DELETE")).toEqual({ ok: true });
    expect(() => mock.handle(uri, "GET")).toThrow(/não encontrada/);
  });

  it("model WebSocket updates refresh KWS availability without invalidating unrelated state", () => {
    const client = new QueryClient();
    const keys = [
      "/voice-triggers/models",
      "/voice-triggers/providers",
      "/voice-triggers/engine/providers",
      "/voice-triggers/status",
    ];

    for (const key of [...keys, "/playback/status"]) {
      client.setQueryData([key], []);
    }

    const previous = client.getQueryData(["/voice-triggers/models"]);
    applyPlaybackMessage(
      client,
      JSON.stringify({
        type: "voice_triggers.models.updated",
        payload: { provider: "native_kws", id: "pentelho__sample.wav" },
      }),
    );

    for (const key of keys) {
      expect(client.getQueryState([key])?.isInvalidated).toBe(true);
    }

    expect(client.getQueryState(["/playback/status"])?.isInvalidated).toBe(false);
    expect(client.getQueryData(["/voice-triggers/models"])).toBe(previous);
    client.clear();
  });
});
