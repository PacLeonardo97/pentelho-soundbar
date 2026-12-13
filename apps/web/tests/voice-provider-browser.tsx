import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";

import { RemoteProviderForm } from "../src/components/voiceTriggers/RemoteProviderForm";
import type { VoiceEngineProviderHealth, VoiceProviderConfig } from "../src/types/voiceTriggers";

const delay = () => new Promise((resolve) => setTimeout(resolve, 80));
function check(value: unknown, message: string): asserts value {
  if (!value) throw new Error(message);
}

function input(id: string, value: string) {
  const element = document.getElementById(id) as HTMLInputElement;
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(element, value);
  element.dispatchEvent(new Event("input", { bubbles: true }));
}

async function run() {
  const root = createRoot(document.getElementById("root")!);
  const client = new QueryClient({ defaultOptions: { mutations: { retry: false } } });
  const provider: VoiceEngineProviderHealth = {
    providerId: "amazon_polly",
    displayName: "Amazon Polly",
    category: "tts",
    state: "configured",
    capabilities: {
      offline: false,
      streaming: true,
      supportsCustomModels: false,
      commercialOptIn: true,
      languages: ["pt-BR"],
      sampleRatesHz: [16000],
    },
    latencyMs: null,
    detail: null,
    lastError: null,
  };
  let initial: VoiceProviderConfig = {
    category: "tts",
    providerId: "amazon_polly",
    enabled: true,
    endpointUrl: "https://polly.sa-east-1.amazonaws.com/v1/speech",
    region: "sa-east-1",
    voiceId: "Camila",
    timeoutMs: 8000,
    hasApiKey: true,
    updatedAt: null,
  };
  let submitted: Record<string, unknown> | undefined;
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async (_url, options) => {
    submitted = JSON.parse(String(options?.body)) as Record<string, unknown>;

    return new Response(JSON.stringify({ error: "Falha simulada; credencial não foi alterada" }), {
      status: 400,
      headers: { "content-type": "application/json" },
    });
  };

  const render = () =>
    flushSync(() =>
      root.render(
        <StrictMode>
          <QueryClientProvider client={client}>
            <RemoteProviderForm
              provider={provider}
              guide={{ requirements: [], needsRegion: true }}
              initial={initial}
              onClose={() => {
                throw new Error("failed save closed form");
              }}
            />
          </QueryClientProvider>
        </StrictMode>,
      ),
    );
  try {
    render();
    await delay();
    input("provider-voice-id", "Thiago");

    const field = document.getElementById("provider-voice-id") as HTMLInputElement;
    field.focus();
    await delay();
    initial = { ...initial, voiceId: "Vitoria", updatedAt: "external-update" };
    render();
    await delay();
    check(
      document.getElementById("provider-voice-id") === field,
      "background update remounted field",
    );
    check(
      field.value === "Thiago" && document.activeElement === field,
      "background update lost draft or focus",
    );
    input("provider-aws-access-key", "test-access");
    input("provider-aws-secret-key", "test-secret");
    input("provider-aws-session-token", "test-session");
    await delay();
    document
      .querySelector("form")!
      .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));

    for (let i = 0; i < 40 && !submitted; i++) await delay();
    check(submitted, "form did not submit");
    check(submitted.voiceId === "Thiago", "submission lost unsaved voice");
    check(typeof submitted.apiKey === "string", "credentials missing from request");

    const credentials = JSON.parse(submitted.apiKey) as Record<string, string>;
    check(
      credentials.secretAccessKey === "test-secret" && credentials.sessionToken === "test-session",
      "AWS credentials not encoded correctly",
    );
    await delay();
    check(
      document.getElementById("provider-voice-id") === field && field.value === "Thiago",
      "failed save reset form",
    );
    check(
      (document.getElementById("provider-aws-secret-key") as HTMLInputElement).value ===
        "test-secret",
      "failed save lost credential draft",
    );

    return { checks: 8 };
  } finally {
    globalThis.fetch = originalFetch;
    flushSync(() => root.unmount());
    client.clear();
  }
}

declare global {
  interface Window {
    runVoiceProviderChecks: () => Promise<Awaited<ReturnType<typeof run>>>;
  }
}
window.runVoiceProviderChecks = run;
