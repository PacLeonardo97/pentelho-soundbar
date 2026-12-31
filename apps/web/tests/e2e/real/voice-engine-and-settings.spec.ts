import { loginAsAdmin } from "../fixtures/auth-helpers";
import { createMediaFixtures, type MediaFixtureSet } from "../fixtures/media-fixtures";
import { expect, test } from "../fixtures/runtime-guard";

test.describe("Real E2E — Voice Engine (provider uniqueness regression, triggers, KWS WAV, secrets), Settings, Diagnostics, and Activity Isolation", () => {
  let media: MediaFixtureSet;

  test.beforeAll(() => {
    media = createMediaFixtures();
  });

  test.afterAll(() => {
    media.cleanup();
  });

  test("REGRESSION: /api/voice-triggers/engine/providers returns strictly unique (category, providerId) and UI renders zero duplicate keys", async ({
    page,
  }) => {
    await loginAsAdmin(page);

    // 1. Verify API uniqueness directly against real Rust backend
    const res = await page.request.get("/api/voice-triggers/engine/providers");
    expect(res.status()).toBe(200);

    const providers = (await res.json()) as Array<{
      category: string;
      providerId: string;
      displayName: string;
    }>;
    expect(providers.length).toBeGreaterThan(0);

    const keys = providers.map((p) => `${p.category}-${p.providerId}`);
    const uniqueKeys = new Set(keys);
    expect(keys.length, `Duplicate providers detected: ${keys.join(", ")}`).toBe(uniqueKeys.size);

    // Explicitly verify commercial TTS providers appear exactly once
    for (const id of ["elevenlabs", "amazon_polly", "azure_speech", "custom_remote_tts"]) {
      const count = providers.filter((p) => p.category === "tts" && p.providerId === id).length;
      expect(count, `Expected tts-${id} exactly once`).toBe(1);
    }

    // 2. Render /voice-triggers?tab=providers — runtime-guard fails on ANY React duplicate-key warning!
    await page.goto("/voice-triggers?tab=providers");
    await expect(page.getByRole("heading", { name: /Serviços de voz/i }).first()).toBeVisible();
    await expect(page.getByText(/ElevenLabs/i)).toHaveCount(1);
    await expect(page.getByText(/Amazon Polly/i)).toHaveCount(1);

    // 3. Visit all Voice Engine tabs cleanly
    for (const tab of ["overview", "triggers", "providers", "models", "lab"]) {
      await page.goto(`/voice-triggers?tab=${tab}`);
      await expect(page.getByRole("heading", { name: /Comandos de voz/i }).first()).toBeVisible();
    }
  });

  test("manages voice triggers CRUD, simulation, KWS WAV sample import/delete, and commercial TTS secret redaction", async ({
    page,
  }) => {
    await loginAsAdmin(page);

    // 1. Create, simulate, update, duplicate, and delete a voice trigger
    const createRes = await page.request.post("/api/voice-triggers", {
      data: {
        name: "E2E Stop Trigger",
        description: "Para a reprodução por voz",
        enabled: true,
        phrases: ["parar tudo agora"],
        matchType: "contains",
        action: "playback.stop",
        parameters: {},
        priority: 5,
        cooldownSeconds: 2,
        minConfidence: 0.7,
        permissions: [],
        responseTts: "Parando",
      },
    });
    expect(createRes.ok(), `create trigger failed: ${await createRes.text()}`).toBe(true);

    const trigger = (await createRes.json()) as { id: string; name: string };

    const simRes = await page.request.post("/api/voice-triggers/simulate", {
      data: { text: "pentelho parar tudo agora" },
    });
    expect(simRes.ok()).toBe(true);

    const dupRes = await page.request.post(
      `/api/voice-triggers/${encodeURIComponent(trigger.id)}/duplicate`,
    );
    expect(dupRes.ok()).toBe(true);

    const duplicated = (await dupRes.json()) as { id: string };

    expect(
      (await page.request.delete(`/api/voice-triggers/${encodeURIComponent(duplicated.id)}`)).ok(),
    ).toBe(true);
    expect(
      (await page.request.delete(`/api/voice-triggers/${encodeURIComponent(trigger.id)}`)).ok(),
    ).toBe(true);

    // 2. Import valid 16kHz KWS WAV sample, preview it, and delete it
    const wavBase64 = media.kwsWavBuffer.toString("base64");
    const importRes = await page.request.post("/api/voice-triggers/models/import-kws", {
      data: {
        filename: "e2e_pentelho_sample.wav",
        dataBase64: wavBase64,
        wakeWord: "pentelho",
      },
    });
    expect(importRes.ok(), `import KWS failed: ${await importRes.text()}`).toBe(true);

    const imported = (await importRes.json()) as { id: string };

    const previewRes = await page.request.get(
      `/api/voice-triggers/models/native_kws/${encodeURIComponent(imported.id)}`,
    );
    expect(previewRes.ok()).toBe(true);

    const delKws = await page.request.delete(
      `/api/voice-triggers/models/native_kws/${encodeURIComponent(imported.id)}`,
    );
    expect(delKws.ok()).toBe(true);

    // 3. Configure commercial TTS provider secret and verify redaction on GET
    const secretKey = "sk-e2e-super-secret-value-never-expose";
    const putCfg = await page.request.put(
      "/api/voice-triggers/engine/providers/tts/elevenlabs/config",
      {
        data: {
          enabled: false,
          apiKey: secretKey,
          voiceId: "21m00Tcm4TlvDq8ikWAM",
        },
      },
    );
    expect(putCfg.ok(), `put provider config failed: ${await putCfg.text()}`).toBe(true);

    const cfgBody = await (
      await page.request.get("/api/voice-triggers/engine/providers/tts/elevenlabs/config")
    ).text();
    expect(cfgBody).not.toContain(secretKey);
    expect(cfgBody).toContain("hasApiKey");

    // 4. Verify provider list remains strictly unique and consistent after config mutation
    const providersAfterRes = await page.request.get("/api/voice-triggers/engine/providers");
    expect(providersAfterRes.status()).toBe(200);

    const providersAfter = (await providersAfterRes.json()) as Array<{
      providerId: string;
      category: string;
    }>;
    const keysAfter = providersAfter.map((p) => `${p.category}:${p.providerId}`);
    expect(new Set(keysAfter).size).toBe(keysAfter.length);
  });

  test("verifies Settings persistence, Diagnostics sanitized export, /version.json no-store, and Activity auth boundaries", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/activity/session", status: [401, 503] });

    await loginAsAdmin(page);

    // Settings persistence
    const patchSettings = await page.request.patch("/api/settings", {
      data: { maxUploadMb: 30 },
    });
    expect(patchSettings.ok()).toBe(true);

    const settingsAfter = (await (await page.request.get("/api/settings")).json()) as {
      application?: { maxUploadMb?: number };
      maxUploadMb?: number;
    };
    expect(settingsAfter.application?.maxUploadMb ?? settingsAfter.maxUploadMb).toBe(30);

    // Diagnostics real metrics & sanitized export
    const diagRes = await page.request.get("/api/diagnostics");
    expect(diagRes.status()).toBe(200);

    const exportRes = await page.request.get("/api/diagnostics/export");
    expect(exportRes.status()).toBe(200);

    const exportText = await exportRes.text();
    expect(exportText).not.toContain("e2e-test-jwt-secret");

    // Non-cached /version.json manifest
    const versionRes = await page.request.get("/version.json");
    expect(versionRes.status()).toBe(200);
    expect(versionRes.headers()["cache-control"]).toContain("no-store");

    const versionJson = (await versionRes.json()) as { version: string };
    expect(typeof versionJson.version).toBe("string");

    // Activity public config reports disabled state when unconfigured; session endpoint fails closed (503/401)
    const activityConfigRes = await page.request.get("/api/activity/config");
    expect(activityConfigRes.status()).toBe(200);

    const activityConfig = (await activityConfigRes.json()) as { enabled: boolean };
    const activitySessionStatus = (await page.request.get("/api/activity/session")).status();
    expect(activitySessionStatus).toBe(activityConfig.enabled ? 401 : 503);
  });
});
