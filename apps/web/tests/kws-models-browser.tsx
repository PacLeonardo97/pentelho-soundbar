import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";

import { VoiceEngineTestLab } from "../src/components/voiceTriggers/VoiceEnginePanel";
import { VoiceModelsSection } from "../src/components/voiceTriggers/VoiceModelsSection";
import { VoiceSettings } from "../src/components/voiceTriggers/VoiceSettings";
import { createVoiceTriggerMock } from "../src/mocks/voiceTriggerMock";
import type { VoiceModelInfo } from "../src/types/voiceTriggers";

let renderError = "";

function check(value: unknown, message: string): asserts value {
  if (!value) throw new Error(message);
}

async function until(checker: () => boolean, message: string) {
  for (let i = 0; i < 100; i++) {
    if (checker()) return;
    await new Promise((resolve) => setTimeout(resolve, 40));
  }

  throw new Error(`${message}: ${renderError} ${document.body.textContent}`);
}

function click(text: string) {
  const button = Array.from(document.querySelectorAll("button")).find(
    (b) => b.textContent?.trim() === text,
  );
  check(button, `Missing button: ${text}`);
  button.click();
}

function change(id: string, value: string) {
  const element = document.getElementById(id) as HTMLInputElement | HTMLSelectElement;
  const prototype =
    element instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(prototype, "value")!.set!.call(element, value);
  element.dispatchEvent(
    new Event(element instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }),
  );
}

function files(names: string[], id?: string) {
  const element = id
    ? (document.getElementById(id) as HTMLInputElement)
    : (document.querySelector(
        '[role="dialog"][aria-modal="true"] input[type="file"]',
      ) as HTMLInputElement);
  const transfer = new DataTransfer();

  for (const name of names)
    transfer.items.add(new File(["RIFF-test"], name, { type: "audio/wav" }));
  element.files = transfer.files;
  element.dispatchEvent(new Event("change", { bubbles: true }));
}

async function run() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const root = createRoot(document.getElementById("root")!, {
    onUncaughtError: (error) => {
      renderError = error instanceof Error ? (error.stack ?? error.message) : String(error);
    },
  });
  const original = globalThis.fetch;
  const mock = createVoiceTriggerMock();
  const models: VoiceModelInfo[] = [];
  const uploads: string[] = [];
  let failSecond = true;
  let laboratory: Record<string, unknown> | undefined;
  let previews = 0;
  const created: string[] = [];
  const revoked: string[] = [];
  const create = URL.createObjectURL;
  const revoke = URL.revokeObjectURL;
  URL.createObjectURL = (blob) => {
    const url = create(blob);
    created.push(url);

    return url;
  };

  URL.revokeObjectURL = (url) => {
    revoked.push(url);
    revoke(url);
  };

  globalThis.fetch = async (url, options) => {
    const path = String(url).replace(/^.*\/api/, "");
    const method = options?.method ?? "GET";
    const payload = options?.body
      ? (JSON.parse(String(options.body)) as Record<string, unknown>)
      : undefined;
    let result: unknown = [];
    if (path === "/voice-triggers/models/import-kws") {
      const name = String(payload?.filename);
      uploads.push(name);
      if (name === "two.wav" && failSecond) {
        failSecond = false;

        return new Response(
          JSON.stringify({ error: "Amostra inválida: falha de validação simulada" }),
          { status: 400, headers: { "content-type": "application/json" } },
        );
      }

      const item: VoiceModelInfo = {
        id: `pentelho__${models.length}.wav`,
        name: "KWS",
        provider: "native_kws",
        kind: "kws",
        language: "pt-BR",
        description: "Template",
        sizeLabel: "12 KB",
        installed: true,
        removable: true,
      };
      check(payload?.wakeWord === "Pentelho", "upload lost wake word");
      models.push(item);
      result = item;
    } else if (path === "/voice-triggers/models") result = [...models];
    else if (path.startsWith("/voice-triggers/models/native_kws/")) {
      if (method === "DELETE") {
        const index = models.findIndex((model) => path.endsWith(model.id));
        models.splice(index, 1);
        result = { ok: true };
      } else {
        previews++;
        result = { audioBase64: "UklGRg==" };
      }
    } else if (path === "/voice-triggers/engine/kws/test") {
      laboratory = payload;
      result = {
        detected: true,
        providerId: "native_kws",
        wakeWord: "pentelho",
        score: 0.96,
        latencyMs: 12,
        trailingCommandText: null,
        durationMs: 900,
      };
    } else if (path === "/voice-triggers/settings") result = mock.handle(path, method, payload);

    return new Response(JSON.stringify(result), {
      headers: { "content-type": "application/json" },
    });
  };

  try {
    flushSync(() =>
      root.render(
        <StrictMode>
          <MemoryRouter>
            <QueryClientProvider client={client}>
              <VoiceModelsSection />
              <VoiceSettings />
              <VoiceEngineTestLab />
            </QueryClientProvider>
          </MemoryRouter>
        </StrictMode>,
      ),
    );
    await until(
      () => Boolean(document.getElementById("voice-wake-provider")),
      "settings not loaded",
    );
    click("KWS (Wake Word)");
    click("Criar modelo Wake Word");
    await until(() => Boolean(document.getElementById("kws-word")), "enrollment modal not open");
    change("kws-word", "Pentelho");
    files(["bad.mp3"]);
    click("Salvar modelo Wake Word");
    await until(
      () => Boolean(document.body.textContent?.includes("Selecione arquivos WAV")),
      "invalid file was not rejected before upload",
    );
    check(uploads.length === 0, "invalid file reached the API");
    click("Remover amostra bad.mp3");
    files(["one.wav", "two.wav", "discard.wav"]);
    await until(
      () => document.querySelectorAll('[role="dialog"] audio').length === 3,
      "local samples missing",
    );

    const firstAudio = document.querySelector('[role="dialog"] audio');
    click("Remover amostra discard.wav");
    await until(
      () => document.querySelectorAll('[role="dialog"] audio').length === 2,
      "multiple sample previews missing",
    );

    check(
      document.querySelector('[role="dialog"] audio') === firstAudio,
      "removing a sample remounted another preview",
    );

    const wordInput = document.getElementById("kws-word");
    wordInput?.focus();
    await client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
    check(
      document.getElementById("kws-word") === wordInput,
      "background fetch remounted word input",
    );
    check(document.activeElement === wordInput, "background fetch stole form focus");
    click("Salvar modelo Wake Word");
    await until(
      () => Boolean(document.body.textContent?.includes("falha de validação simulada")),
      "failed upload diagnostic missing",
    );
    check(
      models.length === 1 && document.querySelectorAll('[role="dialog"] audio').length === 1,
      "successful sample was not retained independently",
    );
    check(
      (document.getElementById("kws-word") as HTMLInputElement).value === "Pentelho",
      "failed upload reset word",
    );
    click("Salvar modelo Wake Word");
    await until(
      () => models.length === 2 && !document.getElementById("kws-word"),
      "retry not completed",
    );
    check(uploads.join(",") === "one.wav,two.wav,two.wav", "retry duplicated a successful sample");
    check(document.body.textContent?.includes("Wake Word: pentelho"), "word model not grouped");

    const summary = Array.from(document.querySelectorAll("summary")).find((element) =>
      element.textContent?.includes("Wake Word: pentelho"),
    );
    check(summary, "word model accordion missing");
    summary.click();
    check(summary.parentElement?.hasAttribute("open"), "word model accordion did not open");
    click("Ouvir amostra");
    await until(
      () => previews === 1 && Boolean(document.querySelector('audio[src^="data:audio/wav"]')),
      "stored preview missing",
    );
    change("voice-wake-provider", "native_kws");
    await until(
      () => (document.getElementById("voice-wake-model") as HTMLSelectElement).options.length === 1,
      "wake selector did not group samples",
    );
    check(
      (document.getElementById("voice-wake-word") as HTMLInputElement)?.value === "pentelho",
      "selecting native model did not set its word",
    );
    change("lab-kws-word", "pentelho");
    files(["test.wav"], "engine-wav-upload");
    await until(
      () =>
        !Array.from(document.querySelectorAll("button")).find((b) => b.textContent === "Testar KWS")
          ?.disabled,
      "lab audio not loaded",
    );
    click("Testar KWS");
    await until(() => Boolean(laboratory), "lab request missing");
    check(
      laboratory?.provider === "native_kws" && laboratory.wakeWord === "pentelho",
      "lab used wrong provider or word",
    );
    click("Remover amostra");
    await until(
      () => Boolean(document.querySelector('dialog[open][aria-busy="false"]')),
      "delete confirmation missing",
    );
    click("Confirmar");
    await until(() => models.length === 1, "individual deletion failed");

    return { checks: 18 };
  } finally {
    flushSync(() => root.unmount());
    client.clear();
    globalThis.fetch = original;
    URL.createObjectURL = create;
    URL.revokeObjectURL = revoke;
    check(
      created.every((url) => revoked.includes(url)),
      "sample object URLs leaked",
    );
  }
}

declare global {
  interface Window {
    runKwsModelsChecks: () => Promise<Awaited<ReturnType<typeof run>>>;
  }
}
window.runKwsModelsChecks = run;
