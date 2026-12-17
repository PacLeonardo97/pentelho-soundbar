import { expect, type Page, test } from "@playwright/test";

function activeMusicSnapshot(sessionId: string, title: string, listeners: number) {
  return {
    active: true,
    sessionId,
    mediaType: "music",
    state: "playing",
    title,
    artist: "Queen",
    album: "A Night at the Opera",
    source: "youtube",
    requestedBy: "admin",
    positionMs: 15_000,
    durationMs: 355_000,
    hasVideo: false,
    listeners,
    transport: {
      kind: "http_ogg_opus",
      streamUrl: `/api/now-playing/stream?sessionId=${sessionId}`,
      mimeType: "audio/ogg; codecs=opus",
      audioCodec: "opus",
      sampleRateHz: 48_000,
      channels: 2,
    },
    startedAt: "2026-12-17T02:10:00.000Z",
    updatedAt: new Date().toISOString(),
  };
}

async function setupAuthenticatedRoutes(
  page: Page,
  getSnapshot: () => unknown,
  volumeRequests: string[],
) {
  // Catch-all registered first (Playwright evaluates routes in LIFO order).
  await page.route("**/api/**", (route) => {
    const url = route.request().url();
    if (url.includes("volume") || url.includes("mute")) {
      volumeRequests.push(url);
    }

    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({}),
    });
  });

  await page.route("**/api/auth/me", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ username: "admin" }),
    }),
  );

  await page.route("**/api/now-playing", (route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(getSnapshot()),
    }),
  );

  // Serve real Ogg/Opus bytes from the local demo fixture for the stream endpoint.
  await page.route("**/api/now-playing/stream*", async (route) => {
    const demo = await page.request.get("/demo/now-playing-sample.ogg");
    const body = await demo.body();
    await route.fulfill({
      status: 200,
      headers: {
        "content-type": "audio/ogg; codecs=opus",
        "cache-control": "no-store, no-cache, must-revalidate",
      },
      body,
    });
  });
}

test.describe("Now Playing browser listening and multi-browser isolation", () => {
  test("navigates to Agora tocando, switches sessions and keeps local volume/mute independent across two browsers", async ({
    browser,
  }) => {
    const volumeRequests: string[] = [];
    let currentSnapshot: unknown = activeMusicSnapshot("sess-e2e-1", "Bohemian Rhapsody", 2);

    const contextA = await browser.newContext();
    const contextB = await browser.newContext();
    const pageA = await contextA.newPage();
    const pageB = await contextB.newPage();

    try {
      await setupAuthenticatedRoutes(pageA, () => currentSnapshot, volumeRequests);
      await setupAuthenticatedRoutes(pageB, () => currentSnapshot, volumeRequests);

      // Navigate via sidebar in Browser A.
      await pageA.goto("/");
      await pageA.getByRole("link", { name: "Agora tocando" }).click();
      await expect(pageA).toHaveURL(/\/now-playing$/);
      await expect(pageA.getByRole("heading", { name: "Bohemian Rhapsody" })).toBeVisible();

      // Open /now-playing directly in Browser B.
      await pageB.goto("/now-playing");
      await expect(pageB.getByRole("heading", { name: "Bohemian Rhapsody" })).toBeVisible();

      // Start local listening in both browsers.
      await pageA.getByRole("button", { name: /Ouvir localmente/i }).click();
      await pageB.getByRole("button", { name: /Ouvir localmente/i }).click();

      // Set Browser A volume to 25% and mute it.
      await pageA.getByRole("slider", { name: "Volume local" }).fill("25");
      await pageA.getByRole("button", { name: "Mutar áudio local" }).click();

      // Set Browser B volume to 85% and keep unmuted.
      await pageB.getByRole("slider", { name: "Volume local" }).fill("85");

      const stateA = await pageA.evaluate(() => {
        const el = document.querySelector("audio");

        return el ? { volume: el.volume, muted: el.muted, src: el.getAttribute("src") } : null;
      });
      const stateB = await pageB.evaluate(() => {
        const el = document.querySelector("audio");

        return el ? { volume: el.volume, muted: el.muted, src: el.getAttribute("src") } : null;
      });

      expect(stateA?.src).toBe("/api/now-playing/stream?sessionId=sess-e2e-1");
      expect(stateA?.volume).toBeCloseTo(0.25, 2);
      expect(stateA?.muted).toBe(true);

      expect(stateB?.src).toBe("/api/now-playing/stream?sessionId=sess-e2e-1");
      expect(stateB?.volume).toBeCloseTo(0.85, 2);
      expect(stateB?.muted).toBe(false);

      // Media switch updates both browsers cleanly to the new sessionId.
      currentSnapshot = activeMusicSnapshot("sess-e2e-2", "Don't Stop Me Now", 2);
      await expect(pageA.getByRole("heading", { name: "Don't Stop Me Now" })).toBeVisible();
      await expect(pageB.getByRole("heading", { name: "Don't Stop Me Now" })).toBeVisible();

      // Zero volume/mute calls ever hit the backend (zero TeamSpeak interference).
      expect(volumeRequests).toEqual([]);
    } finally {
      await contextA.close();
      await contextB.close();
    }
  });
});
