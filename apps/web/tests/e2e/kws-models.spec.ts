import { createVoiceTriggerMock } from "../../src/mocks/voiceTriggerMock";
import type { VoiceModelInfo } from "../../src/types/voiceTriggers";
import { expect, test } from "./fixtures/runtime-guard";

test.describe("KWS enrollment, preview, settings, test lab, and deletion", () => {
  test("validates WAV uploads, retries failed samples without duplication, groups models, tests KWS, and cleans object URLs (18 checks)", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({
      url: "/api/voice-triggers/models/import-kws",
      status: 400,
      method: "POST",
    });

    const mock = createVoiceTriggerMock();
    const models: VoiceModelInfo[] = [];
    const uploads: string[] = [];
    let failSecond = true;
    let laboratory: Record<string, unknown> | undefined;
    let previews = 0;

    await page.route("**/api/**", async (route) => {
      const url = new URL(route.request().url());
      const path = url.pathname.replace(/^\/api/, "");
      const method = route.request().method();
      const rawBody = route.request().postData();
      const payload = rawBody ? (JSON.parse(rawBody) as Record<string, unknown>) : undefined;

      if (path === "/voice-triggers/models/import-kws") {
        const name = String(payload?.filename);
        uploads.push(name);
        expect(payload?.wakeWord).toBe("Pentelho");

        if (name === "two.wav" && failSecond) {
          failSecond = false;
          await route.fulfill({
            status: 400,
            json: { error: "Amostra inválida: falha de validação simulada" },
          });

          return;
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
        models.push(item);
        await route.fulfill({ json: item });

        return;
      }

      if (path === "/voice-triggers/models") {
        await route.fulfill({ json: [...models] });

        return;
      }

      if (path.startsWith("/voice-triggers/models/native_kws/")) {
        if (method === "DELETE") {
          const index = models.findIndex((model) => path.endsWith(model.id));
          models.splice(index, 1);
          await route.fulfill({ json: { ok: true } });

          return;
        }

        previews++;
        await route.fulfill({ json: { audioBase64: "UklGRg==" } });

        return;
      }

      if (path === "/voice-triggers/engine/kws/test") {
        laboratory = payload;
        await route.fulfill({
          json: {
            detected: true,
            providerId: "native_kws",
            wakeWord: "pentelho",
            score: 0.96,
            latencyMs: 12,
            trailingCommandText: null,
            durationMs: 900,
          },
        });

        return;
      }

      if (path === "/voice-triggers/settings") {
        await route.fulfill({ json: mock.handle(path, method, payload) });

        return;
      }

      await route.fulfill({ json: [] });
    });

    await page.goto("/tests/e2e/harness.html?fixture=kws-models");
    await expect(page.locator("#voice-wake-provider")).toBeVisible();

    // Open KWS tab and enrollment modal
    await page.getByRole("button", { name: "Palavra de ativação", exact: true }).click();
    await page.getByRole("button", { name: "Adicionar palavra de ativação" }).click();
    await expect(page.locator("#kws-word")).toBeVisible();

    await page.locator("#kws-word").fill("Pentelho");

    // 1-2. Reject non-WAV file before hitting API
    const modalFileInput = page.locator('[role="dialog"][aria-modal="true"] input[type="file"]');
    await modalFileInput.setInputFiles([
      { name: "bad.mp3", mimeType: "audio/mpeg", buffer: Buffer.from("ID3-test") },
    ]);
    await page.getByRole("button", { name: "Salvar modelo Wake Word" }).click();
    await expect(page.locator("body")).toContainText("Selecione arquivos WAV");
    expect(uploads).toHaveLength(0);

    // 3-5. Remove invalid sample, add 3 WAVs, remove discard.wav without remounting first audio
    await page.getByRole("button", { name: "Remover amostra bad.mp3" }).click();
    await modalFileInput.setInputFiles([
      { name: "one.wav", mimeType: "audio/wav", buffer: Buffer.from("RIFF-test") },
      { name: "two.wav", mimeType: "audio/wav", buffer: Buffer.from("RIFF-test") },
      { name: "discard.wav", mimeType: "audio/wav", buffer: Buffer.from("RIFF-test") },
    ]);
    await expect(page.locator('[role="dialog"] audio')).toHaveCount(3);

    await page.evaluate(() => {
      (window as unknown as Record<string, unknown>).__firstAudio =
        document.querySelector('[role="dialog"] audio');
    });
    await page.getByRole("button", { name: "Remover amostra discard.wav" }).click();
    await expect(page.locator('[role="dialog"] audio')).toHaveCount(2);
    expect(
      await page.evaluate(
        () =>
          document.querySelector('[role="dialog"] audio') ===
          (window as unknown as Record<string, unknown>).__firstAudio,
      ),
    ).toBe(true);

    // 6-7. Background /voice-triggers/models invalidation preserves input node and focus
    const focusPreserved = await page.evaluate(async () => {
      const input = document.getElementById("kws-word")!;
      input.focus();
      await window.__e2e!.invalidateModels!();

      return {
        sameNode: document.getElementById("kws-word") === input,
        focused: document.activeElement === input,
      };
    });
    expect(focusPreserved.sameNode).toBe(true);
    expect(focusPreserved.focused).toBe(true);

    // 8-10. Partial failure retains successful sample and wake word draft
    await page.getByRole("button", { name: "Salvar modelo Wake Word" }).click();
    await expect(page.locator("body")).toContainText("falha de validação simulada");
    expect(models).toHaveLength(1);
    await expect(page.locator('[role="dialog"] audio')).toHaveCount(1);
    await expect(page.locator("#kws-word")).toHaveValue("Pentelho");

    // 11-12. Retry completes without duplicating one.wav and groups under Wake Word: pentelho
    await page.getByRole("button", { name: "Salvar modelo Wake Word" }).click();
    await expect(page.locator("#kws-word")).toHaveCount(0);
    expect(models).toHaveLength(2);
    expect(uploads.join(",")).toBe("one.wav,two.wav,two.wav");
    await expect(page.locator("body")).toContainText("Wake Word: pentelho");

    // 13-14. Accordion opens and stored preview plays
    const summary = page.locator("summary", { hasText: "Wake Word: pentelho" });
    await expect(summary).toBeVisible();
    await summary.click();
    await expect(summary.locator("..")).toHaveAttribute("open", "");
    await page.getByRole("button", { name: "Ouvir amostra" }).first().click();
    await expect.poll(() => previews).toBe(1);
    await expect(page.locator('audio[src^="data:audio/wav"]')).toBeVisible();

    // 15-16. Selecting native_kws groups samples and sets wake word
    await page.locator("#voice-wake-provider").selectOption("native_kws");
    await expect(page.locator("#voice-wake-model option")).toHaveCount(1);
    await expect(page.locator("#voice-wake-word")).toHaveValue("pentelho");

    // 17. Test lab uploads WAV and sends native_kws + pentelho
    await page.locator("#lab-kws-word").selectOption("pentelho");
    await page
      .locator("#engine-wav-upload")
      .setInputFiles([
        { name: "test.wav", mimeType: "audio/wav", buffer: Buffer.from("RIFF-test") },
      ]);

    const testKwsBtn = page.getByRole("button", { name: "Testar palavra de ativação" });
    await expect(testKwsBtn).toBeEnabled();
    await testKwsBtn.click();
    await expect.poll(() => laboratory).toBeDefined();
    expect(laboratory?.provider).toBe("native_kws");
    expect(laboratory?.wakeWord).toBe("pentelho");

    // 18. Individual sample deletion via confirmation dialog + zero leaked object URLs
    await page.getByRole("button", { name: "Remover amostra" }).first().click();
    await expect(page.locator('dialog[open][aria-busy="false"]')).toBeVisible();
    await page.getByRole("button", { name: "Confirmar" }).click();
    await expect.poll(() => models.length).toBe(1);

    const objectUrlAudit = await page.evaluate(() => window.__e2e!.unmountAndCheckObjectUrls!());
    expect(objectUrlAudit.created).toBeGreaterThan(0);
    expect(objectUrlAudit.leaked).toBe(0);
  });
});
