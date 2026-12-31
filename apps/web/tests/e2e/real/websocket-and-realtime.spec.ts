import { getBackendInfo, loginAsAdmin, restartRealBackend } from "../fixtures/auth-helpers";
import { createMediaFixtures, type MediaFixtureSet } from "../fixtures/media-fixtures";
import { expect, test } from "../fixtures/runtime-guard";

test.describe("Real E2E — Multi-Session WebSocket Sync, No Redundant Polling, and Backend Restart Recovery", () => {
  let media: MediaFixtureSet;

  test.beforeAll(() => {
    media = createMediaFixtures();
  });

  test.afterAll(() => {
    media.cleanup();
  });

  test("synchronizes real sound & command mutations between two independent browser sessions via real WebSocket without redundant polling", async ({
    browser,
    page,
    guard,
  }) => {
    await loginAsAdmin(page);
    await page.goto("/sounds");
    await expect(page.getByRole("heading", { name: /Sons/i }).first()).toBeVisible();

    // Open a second completely independent browser context (Session B) watched by runtime-guard
    const contextB = await browser.newContext();
    guard.watchContext(contextB);

    const pageB = await contextB.newPage();

    try {
      await loginAsAdmin(pageB);
      await pageB.goto("/sounds");
      await expect(pageB.getByRole("heading", { name: /Sons/i }).first()).toBeVisible();

      // Track background HTTP GETs on Session B to verify zero redundant polling while WS is connected
      const bgOverviewGets: string[] = [];
      pageB.on("request", (req) => {
        if (req.method() === "GET" && new URL(req.url()).pathname === "/api/overview") {
          bgOverviewGets.push(req.url());
        }
      });

      // Upload a real WAV sound from Session A -> Rust broadcasts sound.created over real /ws
      const uploadRes = await page.request.post("/api/sounds", {
        multipart: {
          name: "E2E Realtime Sync Clip",
          file: {
            name: "sync-clip.wav",
            mimeType: "audio/wav",
            buffer: media.wav2sBuffer,
          },
        },
      });
      expect(uploadRes.ok()).toBe(true);

      const uploaded = (await uploadRes.json()) as { id: number };

      // Session B must receive the sound in real time WITHOUT reloading the page
      await expect(pageB.getByText("E2E Realtime Sync Clip")).toBeVisible({ timeout: 8_000 });

      // Wait 5s to confirm zero redundant /api/overview polling while WebSocket is connected
      await pageB.waitForTimeout(5_000);
      expect(bgOverviewGets.length).toBe(0);

      // Clean up sound and confirm live removal syncs to Session B without reload
      expect((await page.request.delete(`/api/sounds/${uploaded.id}`)).ok()).toBe(true);
      await expect(pageB.getByText("E2E Realtime Sync Clip")).toBeHidden({ timeout: 8_000 });
    } finally {
      await contextB.close();
    }
  });

  test("recovers WebSocket event delivery automatically after a controlled real Rust backend restart", async ({
    page,
    guard,
  }) => {
    // Expect transient 401/502/503 and WS handshake errors only during the brief restart window
    guard.expectHttpError({ url: "/api/", status: [401, 502, 503] });
    guard.expectConsoleError(/WebSocket connection to .*\/ws.* failed/i);
    guard.expectWebSocketError(/\/ws/);

    await loginAsAdmin(page);
    await page.goto("/sounds");
    await expect(page.getByRole("heading", { name: /Sons/i }).first()).toBeVisible();

    const infoBefore = (await getBackendInfo()) as { pid?: number };

    // Restart the actual Rust server process on the same SQLite DB (new PID + new WS epoch!)
    await restartRealBackend();

    const infoAfter = (await getBackendInfo()) as { pid?: number };
    if (infoBefore.pid && infoAfter.pid) {
      expect(infoAfter.pid).not.toBe(infoBefore.pid);
    }

    // Re-authenticate cookie on the new server instance WITHOUT reloading /sounds
    await loginAsAdmin(page);

    // Give the WebSocket client a moment to reconnect to the new server epoch
    await page.waitForTimeout(2_000);

    // Create a new sound on the restarted backend and verify live delivery on the ALREADY-OPEN /sounds page
    const uploadRes = await page.request.post("/api/sounds", {
      multipart: {
        name: "E2E Post-Restart Live Sync",
        file: {
          name: "post-restart.wav",
          mimeType: "audio/wav",
          buffer: media.wav2sBuffer,
        },
      },
    });
    expect(uploadRes.ok()).toBe(true);

    const created = (await uploadRes.json()) as { id: number };

    try {
      await expect(page.getByText("E2E Post-Restart Live Sync")).toBeVisible({ timeout: 10_000 });
    } finally {
      await page.request.delete(`/api/sounds/${created.id}`);
    }

    const readyRes = await page.request.get("/api/ready");
    expect(readyRes.status()).toBe(200);
  });
});
