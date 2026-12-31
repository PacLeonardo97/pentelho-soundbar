import type { Page } from "@playwright/test";

import { expect, test } from "./fixtures/runtime-guard";

const LONG_MUSIC_TITLE =
  "Bohemian Rhapsody — Live at Wembley Stadium 1986 Full Remastered Audio Stream Edition With Very Long Title";

function idleSnapshot() {
  return {
    active: false,
    sessionId: null,
    mediaType: null,
    state: "idle",
    title: null,
    source: null,
    requestedBy: null,
    positionMs: null,
    durationMs: null,
    hasVideo: false,
    listeners: 0,
    transport: null,
    startedAt: null,
    updatedAt: new Date().toISOString(),
  };
}

function activeMusicSnapshot(sessionId: string, title: string) {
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
    listeners: 0,
    transport: {
      kind: "http_ogg_opus",
      streamUrl: `/api/now-playing/stream?sessionId=${sessionId}`,
      mimeType: "audio/ogg; codecs=opus",
      audioCodec: "opus",
      sampleRateHz: 48_000,
      channels: 2,
    },
    startedAt: "2026-12-17T03:00:00.000Z",
    updatedAt: new Date().toISOString(),
  };
}

function activeVideoSnapshot(sessionId: string, title: string) {
  return {
    active: true,
    sessionId,
    mediaType: "video",
    state: "playing",
    title,
    artist: null,
    album: null,
    source: "torrent",
    requestedBy: "admin",
    positionMs: 10_000,
    durationMs: 596_000,
    hasVideo: true,
    listeners: 0,
    transport: {
      kind: "web_rtc",
      audioCodec: "opus",
      videoCodec: "vp8",
      offerUrl: "/api/now-playing/video/offer",
      answerUrl: "/api/now-playing/video/answer",
      iceUrl: "/api/now-playing/video/ice",
      disconnectUrlTemplate: "/api/now-playing/video/viewers/{viewerId}",
    },
    startedAt: "2026-12-17T03:02:00.000Z",
    updatedAt: new Date().toISOString(),
  };
}

interface RealtimeController {
  pushEvent: (type: string, data: unknown) => void;
  httpNowPlayingRequests: string[];
}

async function setupAuthenticatedRoutes(
  page: Page,
  getSnapshot: () => unknown,
  volumeRequests: string[],
): Promise<RealtimeController> {
  const httpNowPlayingRequests: string[] = [];
  const sockets: Array<{ send: (payload: string) => void }> = [];

  await page.routeWebSocket("**/ws", (ws) => {
    sockets.push(ws);
    ws.send(
      JSON.stringify({
        type: "now_playing.snapshot",
        payload: getSnapshot(),
      }),
    );
  });

  // Catch-all registered first (Playwright evaluates routes in LIFO order).
  await page.route("**/api/**", (route) => {
    const url = route.request().url();
    if (url.includes("volume") || url.includes("mute")) {
      volumeRequests.push(url);
    }

    const pathname = new URL(url).pathname;
    if (pathname === "/api/now-playing") {
      httpNowPlayingRequests.push(url);

      return route.fulfill({
        status: 404,
        contentType: "application/json",
        body: JSON.stringify({ error: "Removed: use /ws now_playing events" }),
      });
    }

    if (
      pathname.endsWith("/sounds") ||
      pathname.endsWith("/commands") ||
      pathname.endsWith("/playlists") ||
      pathname.endsWith("/favorites") ||
      pathname.endsWith("/playback/queue") ||
      pathname.endsWith("/channels") ||
      pathname.endsWith("/users")
    ) {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify([]),
      });
    }

    if (
      pathname.endsWith("/history") ||
      pathname.endsWith("/queue") ||
      pathname.endsWith("/videos")
    ) {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          data: [],
          meta: {
            page: 1,
            limit: 20,
            total: 0,
            totalPages: 0,
            hasNextPage: false,
            hasPreviousPage: false,
          },
        }),
      });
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

  return {
    pushEvent: (type, payload) => {
      const encoded = JSON.stringify({ type, payload });

      for (const ws of sockets) {
        try {
          ws.send(encoded);
        } catch {
          // Ignore closed socket handles from previous navigations/reloads.
        }
      }
    },
    httpNowPlayingRequests,
  };
}

test.describe("FloatingMediaPlayer global lifecycle and multi-browser isolation", () => {
  test("truncates long title, opens vertical volume popover above trigger, persists drag/volume/minimize across reload, and hides when ended", async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });

    const volumeRequests: string[] = [];
    let currentSnapshot: unknown = idleSnapshot();
    const realtime = await setupAuthenticatedRoutes(page, () => currentSnapshot, volumeRequests);

    await page.goto("/");

    // Standalone Agora tocando nav link must be removed.
    await expect(page.getByRole("link", { name: "Agora tocando" })).toHaveCount(0);

    // No widget and no restore trigger when idle.
    await expect(page.getByTestId("floating-media-player")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Restaurar player flutuante" })).toHaveCount(0);

    // Media starts via WebSocket -> widget appears automatically at bottom-right.
    currentSnapshot = activeMusicSnapshot("sess-float-1", LONG_MUSIC_TITLE);
    realtime.pushEvent("now_playing.started", currentSnapshot);

    const widget = page.getByTestId("floating-media-player");
    await expect(widget).toBeVisible();
    await expect(widget).toHaveAttribute("data-corner", "bottom-right");

    // Title must stay single-line inside widget bounds with ellipsis and full title tooltip.
    const titleEl = widget.getByTestId("floating-player-title");
    await expect(titleEl).toHaveAttribute("title", LONG_MUSIC_TITLE);

    const titleMetrics = await titleEl.evaluate((el) => {
      const style = window.getComputedStyle(el);
      const widgetEl = el.closest("[data-testid='floating-media-player']") as HTMLElement;

      return {
        textOverflow: style.textOverflow,
        whiteSpace: style.whiteSpace,
        overflowX: style.overflowX,
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
        titleRight: el.getBoundingClientRect().right,
        widgetRight: widgetEl.getBoundingClientRect().right,
      };
    });
    expect(titleMetrics.textOverflow).toBe("ellipsis");
    expect(titleMetrics.whiteSpace).toBe("nowrap");
    expect(titleMetrics.overflowX).toBe("hidden");
    expect(titleMetrics.scrollWidth).toBeGreaterThan(titleMetrics.clientWidth);
    expect(titleMetrics.titleRight).toBeLessThanOrEqual(titleMetrics.widgetRight);

    // Fullscreen button is not shown for audio-only media.
    await expect(widget.getByRole("button", { name: /Tela cheia/i })).toHaveCount(0);

    // Start local listening and navigate across routes -> same <audio> element stays live.
    await widget.getByRole("button", { name: /Assistir/i }).click();
    await page.evaluate(() => {
      const el = document.querySelector("audio");
      if (el) (el as unknown as Record<string, unknown>).__instanceTag = "keep-alive-1";
    });

    await page.getByRole("link", { name: "Sons", exact: true }).click();
    await expect(page).toHaveURL(/\/sounds$/);
    await page.getByRole("link", { name: "Música", exact: true }).click();
    await expect(page).toHaveURL(/\/music$/);

    const sameElement = await page.evaluate(() => {
      const el = document.querySelector("audio") as
        (HTMLAudioElement & { __instanceTag?: string }) | null;

      return el?.__instanceTag ?? null;
    });
    expect(sameElement).toBe("keep-alive-1");

    // Hover volume button -> vertical volume popover opens ABOVE the button and stays open when moving onto slider.
    await expect(widget.getByTestId("floating-volume-popover")).toHaveCount(0);

    const muteBtn = widget.getByRole("button", { name: "Mutar áudio local" });
    await muteBtn.hover();

    const popover = widget.getByTestId("floating-volume-popover");
    await expect(popover).toBeVisible();

    const triggerBox = await muteBtn.boundingBox();
    const popoverBox = await popover.boundingBox();
    expect(triggerBox).not.toBeNull();
    expect(popoverBox).not.toBeNull();
    expect(popoverBox!.y + popoverBox!.height).toBeLessThanOrEqual(triggerBox!.y + 4);

    const slider = popover.getByRole("slider", { name: "Volume local" });
    await slider.hover();
    await expect(popover).toBeVisible();
    await slider.fill("40");

    // Drag widget handle toward top-left -> snaps to top-left.
    const handle = widget.getByTestId("floating-player-drag-handle");
    const handleBox = await handle.boundingBox();
    expect(handleBox).not.toBeNull();
    await page.mouse.move(handleBox!.x + 20, handleBox!.y + 10);
    await page.mouse.down();
    await page.mouse.move(40, 40, { steps: 6 });
    await page.mouse.up();
    await expect(widget).toHaveAttribute("data-corner", "top-left");

    await widget.getByRole("button", { name: "Minimizar player" }).click();
    await expect(widget).toHaveAttribute("data-minimized", "true");

    await page.reload();
    await expect(widget).toBeVisible();
    await expect(widget).toHaveAttribute("data-corner", "top-left");
    await expect(widget).toHaveAttribute("data-minimized", "true");

    // Close locally -> header restore button appears -> restore brings widget back expanded.
    await widget.getByRole("button", { name: "Fechar player local" }).click();
    await expect(widget).toHaveCount(0);

    const restoreBtn = page.getByRole("button", { name: "Restaurar player flutuante" });
    await expect(restoreBtn).toBeVisible();
    await restoreBtn.click();
    await expect(widget).toBeVisible();
    await expect(widget).toHaveAttribute("data-minimized", "false");

    // Media ends via WebSocket -> widget and restore button disappear completely.
    currentSnapshot = idleSnapshot();
    realtime.pushEvent("now_playing.ended", currentSnapshot);
    await expect(widget).toHaveCount(0);
    await expect(restoreBtn).toHaveCount(0);
    expect(volumeRequests).toEqual([]);
    expect(realtime.httpNowPlayingRequests).toEqual([]);
  });

  test("keeps local volume and mute independent across two browsers with zero TeamSpeak viewers", async ({
    browser,
  }) => {
    const volumeRequests: string[] = [];
    let currentSnapshot: unknown = activeMusicSnapshot("sess-multi-1", "Bohemian Rhapsody");

    const contextA = await browser.newContext();
    const contextB = await browser.newContext();
    const pageA = await contextA.newPage();
    const pageB = await contextB.newPage();

    try {
      const realtimeA = await setupAuthenticatedRoutes(
        pageA,
        () => currentSnapshot,
        volumeRequests,
      );
      const realtimeB = await setupAuthenticatedRoutes(
        pageB,
        () => currentSnapshot,
        volumeRequests,
      );

      await pageA.goto("/");
      await pageB.goto("/music");

      const widgetA = pageA.getByTestId("floating-media-player");
      const widgetB = pageB.getByTestId("floating-media-player");
      await expect(widgetA).toBeVisible();
      await expect(widgetB).toBeVisible();

      await widgetA.getByRole("button", { name: /Assistir/i }).click();
      await widgetB.getByRole("button", { name: /Assistir/i }).click();

      await widgetA.getByRole("button", { name: "Mutar áudio local" }).hover();
      await widgetA.getByRole("slider", { name: "Volume local" }).fill("25");
      await widgetA.getByRole("button", { name: "Mutar áudio local" }).click();

      await widgetB.getByRole("button", { name: "Mutar áudio local" }).hover();
      await widgetB.getByRole("slider", { name: "Volume local" }).fill("85");

      const stateA = await pageA.evaluate(() => {
        const el = document.querySelector("audio");

        return el ? { volume: el.volume, muted: el.muted, src: el.getAttribute("src") } : null;
      });
      const stateB = await pageB.evaluate(() => {
        const el = document.querySelector("audio");

        return el ? { volume: el.volume, muted: el.muted, src: el.getAttribute("src") } : null;
      });

      expect(stateA?.src).toBe("/api/now-playing/stream?sessionId=sess-multi-1");
      expect(stateA?.volume).toBeCloseTo(0.25, 2);
      expect(stateA?.muted).toBe(true);

      expect(stateB?.src).toBe("/api/now-playing/stream?sessionId=sess-multi-1");
      expect(stateB?.volume).toBeCloseTo(0.85, 2);
      expect(stateB?.muted).toBe(false);

      // Media switch over WebSocket updates both floating widgets cleanly without HTTP polling.
      currentSnapshot = activeMusicSnapshot("sess-multi-2", "Don't Stop Me Now");
      realtimeA.pushEvent("now_playing.started", currentSnapshot);
      realtimeB.pushEvent("now_playing.started", currentSnapshot);
      await expect(widgetA.getByText("Don't Stop Me Now")).toBeVisible();
      await expect(widgetB.getByText("Don't Stop Me Now")).toBeVisible();

      expect(volumeRequests).toEqual([]);
      expect(realtimeA.httpNowPlayingRequests).toEqual([]);
      expect(realtimeB.httpNowPlayingRequests).toEqual([]);
    } finally {
      await pageA.unrouteAll({ behavior: "ignoreErrors" });
      await pageB.unrouteAll({ behavior: "ignoreErrors" });
      await contextA.close();
      await contextB.close();
    }
  });

  test("toggles native fullscreen exclusively on the video playback stage without recreating the video element", async ({
    page,
  }) => {
    const volumeRequests: string[] = [];
    const currentSnapshot: unknown = activeVideoSnapshot("sess-vid-fs", "Big Buck Bunny");
    const realtime = await setupAuthenticatedRoutes(page, () => currentSnapshot, volumeRequests);

    await page.goto("/");

    const widget = page.getByTestId("floating-media-player");
    await expect(widget).toBeVisible();

    const fsBtn = widget.getByRole("button", { name: "Tela cheia" });
    await expect(fsBtn).toBeVisible();
    await expect(fsBtn).toHaveAttribute("aria-pressed", "false");

    // Tag the <video> DOM element to ensure it is never recreated across fullscreen transitions.
    await page.evaluate(() => {
      const video = document.querySelector("video");
      if (video) (video as unknown as Record<string, unknown>).__videoTag = "video-keep-1";
    });

    await fsBtn.click();

    await expect(
      widget.getByRole("button", { name: "Sair da tela cheia", exact: true }),
    ).toBeVisible();

    const fullscreenTestId = await page.evaluate(
      () => document.fullscreenElement?.getAttribute("data-testid") ?? null,
    );
    expect(fullscreenTestId).toBe("floating-video-stage");

    // Exit fullscreen via the button rendered inside the fullscreen video stage.
    await page.getByRole("button", { name: "Sair da tela cheia (vídeo)" }).click();
    await expect(widget.getByRole("button", { name: "Tela cheia", exact: true })).toBeVisible();

    const exitedFullscreen = await page.evaluate(() => document.fullscreenElement === null);
    expect(exitedFullscreen).toBe(true);

    const preservedTag = await page.evaluate(() => {
      const video = document.querySelector("video") as
        (HTMLVideoElement & { __videoTag?: string }) | null;

      return video?.__videoTag ?? null;
    });
    expect(preservedTag).toBe("video-keep-1");
    expect(realtime.httpNowPlayingRequests).toEqual([]);
  });

  test("loads /voice-triggers via /api/voice-triggers without trailing-slash redirect or connection refusal", async ({
    page,
  }) => {
    const volumeRequests: string[] = [];
    const voiceTriggerRequests: string[] = [];
    const realtime = await setupAuthenticatedRoutes(page, () => idleSnapshot(), volumeRequests);

    await page.route("**/api/voice-triggers", (route) => {
      voiceTriggerRequests.push(new URL(route.request().url()).pathname);

      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify([
          {
            id: "vt-1",
            name: "Tocar música",
            description: "Inicia música via voz",
            enabled: true,
            phrases: ["tocar música {query}"],
            matchType: "pattern",
            action: "music.play",
            parameters: {},
            priority: 10,
            cooldownSeconds: 3,
            minConfidence: 0.7,
            requireWakeWord: true,
            permissions: [],
            responseTts: "Tocando {query}",
            createdAt: "2026-12-18T12:00:00Z",
            updatedAt: "2026-12-18T12:00:00Z",
          },
        ]),
      });
    });

    await page.route("**/api/voice-triggers/settings", (route) =>
      route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          enabled: false,
          wakeWord: "pentelho",
          language: "pt-BR",
          sttProvider: "whisper",
          sttModel: "ggml-tiny.bin",
          kwsProvider: "vosk_kws",
          vadProvider: "earshot",
          ttsProvider: "piper",
          ttsEnabled: true,
        }),
      }),
    );

    await page.route("**/api/voice-triggers/status", (route) =>
      route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          enabled: false,
          state: "disabled",
          activeSessions: 0,
        }),
      }),
    );

    await page.route("**/api/voice-triggers/providers", (route) =>
      route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ vad: [], kws: [], stt: [], tts: [] }),
      }),
    );

    await page.goto("/voice-triggers?tab=triggers");
    await expect(page.getByRole("heading", { name: "Tocar música" })).toBeVisible();
    expect(voiceTriggerRequests).toContain("/api/voice-triggers");
    expect(realtime.httpNowPlayingRequests).toEqual([]);
  });
});

test("exposes clear navigation and keyboard focus on a narrow viewport", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => localStorage.setItem("soundbot:sidebar:open", "false"));
  await setupAuthenticatedRoutes(page, idleSnapshot, []);
  await page.route(/\/api\/voice-triggers(?:\/engine\/providers|\/models|\/providers)?$/, (route) =>
    route.fulfill({ json: [] }),
  );
  await page.route("**/api/voice-triggers/settings", (route) =>
    route.fulfill({
      json: {
        enabled: false,
        wakeWord: "pentelho",
        sttProvider: "whisper",
        ttsProvider: "piper",
        language: "pt-BR",
      },
    }),
  );
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

  await page.keyboard.press("Tab");

  const skip = page.getByRole("link", { name: "Ir para o conteúdo" });
  await expect(skip).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("main")).toBeFocused();

  const open = page.getByRole("button", { name: "Abrir menu lateral" });
  await open.focus();
  await page.keyboard.press("Enter");

  const menu = page.getByRole("dialog", { name: "Menu lateral" });
  const close = menu.getByRole("button", { name: "Fechar menu lateral" });
  await expect(close).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(menu.getByRole("button", { name: "Sair" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(open).toBeFocused();

  await open.click();
  await menu.getByRole("link", { name: "Comandos de voz", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Comandos de voz", exact: true })).toBeVisible();
  await expect(page.getByRole("main")).toBeFocused();

  const tabs = page.getByRole("tablist", { name: "Seções de comandos de voz" });
  const overview = tabs.getByRole("tab", { name: "Visão geral e configuração" });
  await overview.press("ArrowRight");
  await expect(tabs.getByRole("tab", { name: "Comandos e histórico" })).toBeFocused();
  await overview.press("Home");
  await expect(overview).toHaveAttribute("aria-selected", "true");

  await page.setViewportSize({ width: 320, height: 844 });

  const content = page.getByRole("main");
  await expect
    .poll(() => content.evaluate((element) => element.scrollWidth <= element.clientWidth))
    .toBe(true);
});

test("moves a queued sound using the keyboard and keeps its controls reachable", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => localStorage.setItem("soundbot:sidebar:open", "false"));
  await setupAuthenticatedRoutes(page, idleSnapshot, []);

  let items = [
    { id: "one", title: "Primeiro som", kind: "sound", durationMs: 5000 },
    { id: "two", title: "Segundo som", kind: "sound", durationMs: 4000 },
  ];
  const moves: string[][] = [];

  await page.route(/\/api\/queue\?/, (route) =>
    route.fulfill({ json: { data: items, meta: { totalPages: 1 } } }),
  );
  await page.route("**/api/queue/reorder", async (route) => {
    const { ids } = route.request().postDataJSON() as { ids: string[] };
    moves.push(ids);
    items = ids.map((id) => items.find((item) => item.id === id)!);
    await route.fulfill({ json: { ok: true } });
  });
  await page.goto("/sounds");

  const move = page.getByRole("button", { name: "Mover Segundo som para cima" });
  await move.press("Enter");
  await expect(move).toHaveAttribute("aria-disabled", "true");
  await expect(move).toBeFocused();

  const queue = page.getByRole("region", { name: "Fila de reprodução" });
  await expect(queue.getByRole("article").first()).toContainText("Segundo som");
  expect(moves).toEqual([["two", "one"]]);
});
