import { describe, expect, it, vi } from "vitest";

import {
  remoteProviderPayload,
  remoteProviderSchema,
} from "../../src/features/voice-triggers/provider-config";
import { api, BackendError } from "../../src/lib/api";
import { applyVoiceDiagnostic, useVoiceDiagnostics } from "../../src/state/voice-diagnostics";
import {
  applyVoiceModelProgress,
  useVoiceModelDownloads,
} from "../../src/state/voice-model-downloads";
import { readVoiceDiagnostic, type VoiceDiagnostic } from "../../src/types/voiceDiagnostic";

const diagnostic: VoiceDiagnostic = {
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

describe("voice diagnostics, downloads store, and Polly credentials", () => {
  it("REST voice 5xx preserves actionable provider diagnostic", async () => {
    vi.stubGlobal(
      "fetch",
      async () =>
        new Response(JSON.stringify({ error: diagnostic.message, diagnostic }), {
          status: 503,
          headers: { "content-type": "application/json" },
        }),
    );

    try {
      await expect(
        api("/voice-triggers/engine/tts/synthesize", "POST", { text: "test" }),
      ).rejects.toSatisfy((error: unknown) => {
        expect(error).toBeInstanceOf(BackendError);

        const backendError = error as BackendError;
        expect(backendError.diagnostic).toEqual(diagnostic);
        expect(backendError.message).toBe(diagnostic.message);

        return true;
      });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("voice diagnostic events update only the voice diagnostic store and reject malformed events", () => {
    useVoiceDiagnostics.getState().clear();
    applyVoiceDiagnostic({ diagnostic, fallbackProvider: "piper" });

    const state = useVoiceDiagnostics.getState();
    expect(state.latest?.diagnostic).toBe(diagnostic);
    expect(state.latest?.fallbackProvider).toBe("piper");
    applyVoiceDiagnostic({ diagnostic: { message: "invalid" } });
    expect(useVoiceDiagnostics.getState()).toBe(state);
    expect(readVoiceDiagnostic({ ...diagnostic, httpStatus: "404" })).toBeUndefined();
    expect(readVoiceDiagnostic({ ...diagnostic, responseBody: {} })).toBeUndefined();
    useVoiceDiagnostics.getState().clear();
  });

  it("model download failure retains its original diagnostic from WebSocket", () => {
    applyVoiceModelProgress({
      id: "test",
      provider: "piper",
      status: "error",
      error: diagnostic.message,
      diagnostic,
    });
    expect(useVoiceModelDownloads.getState().byKey["piper:test"]?.diagnostic).toBe(diagnostic);
    useVoiceModelDownloads.getState().clear("piper", "test");
  });

  it("Polly credential payload preserves saved secrets and validates complete replacements", () => {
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
    expect(remoteProviderPayload(value, true).apiKey).toBeUndefined();
    expect(remoteProviderPayload(value, true).clearApiKey).toBe(false);
    expect(remoteProviderSchema.safeParse({ ...value, awsAccessKeyId: "access" }).success).toBe(
      false,
    );

    const replacement = {
      ...value,
      clearApiKey: true,
      awsAccessKeyId: "access",
      awsSecretAccessKey: "secret",
      awsSessionToken: "session",
    };
    expect(remoteProviderSchema.safeParse(replacement).success).toBe(true);

    const payload = remoteProviderPayload(replacement, true);
    expect(JSON.parse(payload.apiKey ?? "{}")).toEqual({
      accessKeyId: "access",
      secretAccessKey: "secret",
      sessionToken: "session",
    });
    expect(payload.clearApiKey).toBe(false);
    expect(remoteProviderPayload({ ...value, clearApiKey: true }, true).clearApiKey).toBe(true);
  });
});
