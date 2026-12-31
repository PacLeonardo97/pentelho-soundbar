import { expect, test } from "./fixtures/runtime-guard";

test.describe("RemoteProviderForm resilience", () => {
  test("preserves draft, focus, and AWS credentials across background updates and failed saves (8 checks)", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({
      url: "/api/voice-triggers/engine/providers/tts/amazon_polly/config",
      status: 400,
      method: "PUT",
    });

    let submitted: Record<string, unknown> | undefined;

    await page.route("**/api/**", async (route) => {
      submitted = route.request().postDataJSON() as Record<string, unknown>;
      await route.fulfill({
        status: 400,
        json: { error: "Falha simulada; credencial não foi alterada" },
      });
    });

    await page.goto("/tests/e2e/harness.html?fixture=voice-provider");

    const voiceField = page.locator("#provider-voice-id");
    await voiceField.fill("Thiago");
    await voiceField.focus();

    // 1 & 2. Background initial prop update preserves DOM identity, draft, and focus
    const afterBackgroundUpdate = await page.evaluate(async () => {
      const field = document.getElementById("provider-voice-id") as HTMLInputElement;
      window.__e2e!.updateProviderInitial!({
        voiceId: "Vitoria",
        updatedAt: "external-update",
      });
      await new Promise((resolve) => setTimeout(resolve, 80));

      return {
        sameNode: document.getElementById("provider-voice-id") === field,
        value: field.value,
        focused: document.activeElement === field,
      };
    });
    expect(afterBackgroundUpdate.sameNode).toBe(true);
    expect(afterBackgroundUpdate.value).toBe("Thiago");
    expect(afterBackgroundUpdate.focused).toBe(true);

    // Fill AWS credentials and submit
    await page.locator("#provider-aws-access-key").fill("test-access");
    await page.locator("#provider-aws-secret-key").fill("test-secret");
    await page.locator("#provider-aws-session-token").fill("test-session");

    await page.evaluate(() => {
      document
        .querySelector("form")!
        .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });

    // 3-6. Submission sends unsaved voice and JSON-encoded AWS credentials
    await expect.poll(() => submitted).toBeDefined();
    expect(submitted?.voiceId).toBe("Thiago");
    expect(typeof submitted?.apiKey).toBe("string");

    const credentials = JSON.parse(String(submitted?.apiKey)) as Record<string, string>;
    expect(credentials.secretAccessKey).toBe("test-secret");
    expect(credentials.sessionToken).toBe("test-session");

    // 7 & 8. Failed save does not close form, reset voiceId, or lose credential draft
    await expect(page.locator("#provider-voice-id")).toHaveValue("Thiago");
    await expect(page.locator("#provider-aws-secret-key")).toHaveValue("test-secret");
    expect(await page.evaluate(() => window.__e2e?.wasProviderClosed?.())).toBe(false);
  });
});
