import { expect, test } from "./fixtures/runtime-guard";

test.describe("Mocked E2E — Version Update Banner, Chunk Recovery, Rollback, and Discord Activity Isolation", () => {
  test("detects newer version, respects per-version dismiss, handles vite:preloadError without auto-reload, and supports rollback", async ({
    page,
  }) => {
    let remoteVersion = "2026.12.31-v2";

    await page.route("**/api/auth/me", (route) =>
      route.fulfill({ json: { id: 1, username: "admin", role: "admin" } }),
    );
    await page.route("**/api/overview", (route) =>
      route.fulfill({
        json: {
          bot: { connected: false, channelId: null, error: null },
          counts: { sounds: 2, commands: 1, users: 0, channels: 0 },
          autoChannel: {
            enabled: false,
            state: "IDLE",
            channelId: null,
            channelName: null,
            channelUsers: 0,
            serverUsers: 0,
            nextTarget: null,
            channelChangeAt: null,
            disconnectAt: null,
            reconnectAt: null,
            lastReason: null,
          },
          playback: {
            current: null,
            progressMs: 0,
            volume: 100,
            musicVolume: 50,
            soundVolumes: { teamspeak: 100, discord: 100, web: 100 },
            musicVolumes: { teamspeak: 50, discord: 50, web: 50 },
            paused: false,
            repeat: "off",
          },
          video: {
            state: "IDLE",
            currentVideo: null,
            position: 0,
            duration: null,
            volume: 50,
            viewers: 0,
            resolution: "",
            fps: 0,
            bitrateKbps: 0,
            seekable: false,
            available: true,
          },
          recentHistory: [],
          generatedAt: new Date().toISOString(),
        },
      }),
    );
    await page.route("**/api/queue**", (route) =>
      route.fulfill({
        json: {
          data: [],
          meta: {
            page: 1,
            limit: 20,
            total: 0,
            totalPages: 0,
            hasNextPage: false,
            hasPreviousPage: false,
          },
        },
      }),
    );
    await page.route("**/version.json", (route) =>
      route.fulfill({
        headers: { "Cache-Control": "no-store" },
        json: { version: remoteVersion, builtAt: new Date().toISOString() },
      }),
    );

    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    // Update banner appears without auto-reloading the page
    const banner = page.getByTestId("update-available-banner");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("Nova versão do painel disponível");

    // Dismissing v2 keeps banner hidden when online/focus re-checks the same version
    await page.getByRole("button", { name: /Adiar atualização/i }).click();
    await expect(banner).not.toBeVisible();
    await page.evaluate(() => window.dispatchEvent(new Event("online")));
    await page.waitForTimeout(150);
    await expect(banner).not.toBeVisible();

    // Rollback (different version string) re-shows the banner cleanly without auto-reload
    remoteVersion = "2026.12.30-v1-rollback";
    await page.evaluate(() => window.dispatchEvent(new Event("online")));
    await expect(banner).toBeVisible();

    // Chunk preload error is handled without reload loop
    await page.getByRole("button", { name: /Adiar atualização/i }).click();
    await expect(banner).not.toBeVisible();

    const prevented = await page.evaluate(() => {
      const ev = new Event("vite:preloadError", { cancelable: true });
      window.dispatchEvent(ev);

      return ev.defaultPrevented;
    });
    expect(prevented).toBe(true);
    await expect(banner).toBeVisible();
  });

  test("Discord Activity entrypoint loads standalone outside Discord without touching private admin APIs", async ({
    page,
  }) => {
    const privateApiCalls: string[] = [];
    page.on("request", (req) => {
      const pathname = new URL(req.url()).pathname;
      if (pathname.startsWith("/api/") && !pathname.startsWith("/api/activity/")) {
        privateApiCalls.push(pathname);
      }
    });

    await page.route("**/api/activity/config", (route) =>
      route.fulfill({ json: { enabled: true, clientId: "1234567890" } }),
    );

    await page.goto("/activity");
    await expect(page.getByText(/Abra pelo Discord/i)).toBeVisible();
    expect(privateApiCalls).toEqual([]);
  });
});
