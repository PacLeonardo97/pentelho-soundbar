import assert from "node:assert/strict";
import { test } from "node:test";

import React from "react";
import { renderToStaticMarkup } from "react-dom/server";

import { VoiceDiagnosticAlert } from "../src/components/voiceTriggers/VoiceDiagnosticAlert.tsx";
import { api, BackendError } from "../src/lib/api.ts";
import { applyVoiceDiagnostic, useVoiceDiagnostics } from "../src/state/voice-diagnostics.ts";
import {
  applyVoiceModelProgress,
  useVoiceModelDownloads,
} from "../src/state/voice-model-downloads.ts";
import { readVoiceDiagnostic } from "../src/types/voiceDiagnostic.ts";

const diagnostic = {
  provider: "elevenlabs",
  category: "tts",
  model: "model",
  voice: "voice",
  code: "remote_not_found",
  httpStatus: 404,
  providerCode: "voice_not_found",
  message: "O recurso solicitado não foi encontrado no provider.",
  technicalDetails: '{"message":"Voice unavailable"}',
  possibleCause: "O identificador da voz pode estar incorreto.",
  recommendedAction: "Confira a voz configurada.",
  recoverable: false,
  correlationId: "correlation-test",
};

test("REST voice 5xx preserves actionable provider diagnostic", async () => {
  const original = globalThis.fetch;
  globalThis.fetch = async () =>
    new Response(JSON.stringify({ error: diagnostic.message, diagnostic }), {
      status: 503,
      headers: { "content-type": "application/json" },
    });
  try {
    await assert.rejects(
      api("/voice-triggers/engine/tts/synthesize", "POST", { text: "test" }),
      (error) => {
        assert.ok(error instanceof BackendError);
        assert.deepEqual(error.diagnostic, diagnostic);
        assert.equal(error.message, diagnostic.message);

        return true;
      },
    );
  } finally {
    globalThis.fetch = original;
  }
});

test("voice error renders Portuguese guidance, technical disclosure and fallback identity", () => {
  const html = renderToStaticMarkup(
    React.createElement(VoiceDiagnosticAlert, { diagnostic, fallbackProvider: "piper" }),
  );

  for (const text of [
    "Possível causa:",
    "Ação recomendada:",
    "<details>",
    "Copiar diagnóstico",
    "correlation-test",
    "elevenlabs",
    "piper",
    "HTTP confirmado: 404",
  ]) {
    assert.ok(html.includes(text), text);
  }
});

test("voice diagnostic events update only the voice diagnostic store and reject malformed events", () => {
  useVoiceDiagnostics.getState().clear();
  applyVoiceDiagnostic({ diagnostic, fallbackProvider: "piper" });

  const state = useVoiceDiagnostics.getState();
  assert.equal(state.latest.diagnostic, diagnostic);
  assert.equal(state.latest.fallbackProvider, "piper");
  applyVoiceDiagnostic({ diagnostic: { message: "invalid" } });
  assert.equal(useVoiceDiagnostics.getState(), state);
  assert.equal(readVoiceDiagnostic({ ...diagnostic, httpStatus: "404" }), undefined);
  assert.equal(readVoiceDiagnostic({ ...diagnostic, responseBody: {} }), undefined);
  useVoiceDiagnostics.getState().clear();
});

test("model download failure retains its original diagnostic from WebSocket", () => {
  applyVoiceModelProgress({
    id: "test",
    provider: "piper",
    status: "error",
    error: diagnostic.message,
    diagnostic,
  });
  assert.equal(useVoiceModelDownloads.getState().byKey["piper:test"].diagnostic, diagnostic);
  useVoiceModelDownloads.getState().clear("piper", "test");
});

test("Polly credential payload preserves saved secrets and validates complete replacements", async () => {
  const { remoteProviderPayload, remoteProviderSchema } =
    await import("../src/features/voice-triggers/provider-config.ts");
  const value = {
    enabled: true,
    endpointUrl: "https://polly.sa-east-1.amazonaws.com/v1/speech",
    apiKey: "",
    clearApiKey: false,
    region: "sa-east-1",
    voiceId: "Camila",
    timeoutMs: 8000,
    awsAccessKeyId: "",
    awsSecretAccessKey: "",
    awsSessionToken: "",
  };
  assert.equal(remoteProviderPayload(value, true).apiKey, undefined);
  assert.equal(remoteProviderPayload(value, true).clearApiKey, false);
  assert.equal(
    remoteProviderSchema.safeParse({ ...value, awsAccessKeyId: "access" }).success,
    false,
  );

  const replacement = {
    ...value,
    clearApiKey: true,
    awsAccessKeyId: "access",
    awsSecretAccessKey: "secret",
    awsSessionToken: "session",
  };
  assert.equal(remoteProviderSchema.safeParse(replacement).success, true);

  const payload = remoteProviderPayload(replacement, true);
  assert.deepEqual(JSON.parse(payload.apiKey), {
    accessKeyId: "access",
    secretAccessKey: "secret",
    sessionToken: "session",
  });
  assert.equal(payload.clearApiKey, false);
  assert.equal(remoteProviderPayload({ ...value, clearApiKey: true }, true).clearApiKey, true);
});
