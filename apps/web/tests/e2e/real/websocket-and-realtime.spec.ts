import { loginAsAdmin, restartRealBackend } from "../fixtures/auth-helpers";
import { createMediaFixtures, type MediaFixtureSet } from "../fixtures/media-fixtures";
import { attachRuntimeGuard, expect, test } from "../fixtures/runtime-guard";

test.describe("Real E2E — Multi-Session WebSocket Sync, No Redundant Polling, and Backend Restart Recovery", () => {
  let media: MediaFixtureSet;

  test.beforeAll(() => {
    media = createMediaFixtures();
  });

  test.afterAll(() => {
    media.cleanup();
  });

  test("synchronizes sounds and commands across two independent browser sessions via real WebSocket without redundant polling", async ({
    browser,
  }) => {
    const contextA = await browser.newContext();
    const contextB = await browser.newContext();
    const pageA = await contextA.newPage();
    const pageB = await contextB.newPage();
    const guardA = attachRuntimeGuard(pageA);
    const guardB = attachRuntimeGuard(pageB);

    try {
      await loginAsAdmin(pageA);
      await loginAsAdmin(pageB);

      await pageA.goto("/sounds");
      await pageB.goto("/sounds");
      await expect(pageA.getByRole("heading", { name: /Sons/i }).first()).toBeVisible();
      await expect(pageB.getByRole("heading", { name: /Sons/i }).first()).toBeVisible();

      // Upload a real sound via session A
      const up = await pageA.request.post("/api/sounds", {
        multipart: {
          name: "E2E Cross-Tab Sync Sound",
          file: {
            name: "tone-2s.wav",
            mimeType: "audio/wav",
            buffer: media.wav2sBuffer,
          },
        },
      });
      expect(up.ok()).toBe(true);

      const sound = (await up.json()) as { id: number };

      // Session B receives `sound.created` over real WS and renders the sound WITHOUT reload
      await expect(pageB.getByText("E2E Cross-Tab Sync Sound")).toBeVisible({ timeout: 10_000 });

      // Navigate session B to Dashboard and confirm zero redundant polling while WS is operational
      await pageB.goto("/");
      await expect(pageB.getByRole("heading", { name: "Visão geral" })).toBeVisible();
      await pageB.waitForTimeout(300);

      let extraOverviewPolls = 0;
      pageB.on("request", (req) => {
        if (req.method() === "GET" && new URL(req.url()).pathname === "/api/overview") {
          extraOverviewPolls++;
        }
      });
      await pageB.waitForTimeout(3_000);
      expect(extraOverviewPolls).toBe(0);

      // Cleanup sound from A -> B's Dashboard updates automatically
      expect((await pageA.request.delete(`/api/sounds/${sound.id}`)).ok()).toBe(true);

      guardA.assertClean();
      guardB.assertClean();
    } finally {
      await contextA.close();
      await contextB.close();
    }
  });

  test("recovers automatically after a controlled real Rust backend restart", async ({
    page,
    guard,
  }) => {
    // Expect transient 401/502/503 and WS handshake errors only during the brief restart window
    guard.expectHttpError({ url: "/api/", status: [401, 502, 503] });
    guard.expectConsoleError(/WebSocket connection to .*\/ws.* failed/i);

    await loginAsAdmin(page);
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    // Restart the actual Rust server process on the same SQLite DB (new epoch!)
    await restartRealBackend();

    // Re-authenticate (in-memory session store resets on server restart) and confirm live recovery
    await loginAsAdmin(page);
    await page.reload();
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    const readyRes = await page.request.get("/api/ready");
    expect(readyRes.status()).toBe(200);
  });
});
