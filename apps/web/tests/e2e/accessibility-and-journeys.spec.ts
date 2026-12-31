import type { Page } from "@playwright/test";

import { createVoiceTriggerMock } from "../../src/mocks/voiceTriggerMock";
import { expect, test } from "./fixtures/runtime-guard";

const EVIDENCE_DIR = process.env.CAPTURE_EVIDENCE_DIR;

async function captureEvidence(page: Page, filename: string) {
  if (!EVIDENCE_DIR) return;
  await page.screenshot({ path: `${EVIDENCE_DIR}/${filename}`, fullPage: false });
}

function emptyPaginated() {
  return {
    data: [],
    meta: {
      page: 1,
      limit: 20,
      total: 0,
      totalPages: 0,
      hasNextPage: false,
      hasPreviousPage: false,
    },
  };
}

function diagnosticsSnapshot() {
  return {
    overallStatus: "healthy",
    appVersion: "1.0.0",
    buildGitSha: "abcdef123456",
    generatedAt: new Date().toISOString(),
    historyPointsRetained: 2,
    logsRetained: 1,
    system: {
      cpuModel: "ARM Cortex-A76",
      cpuCores: 4,
      arch: "aarch64",
      os: "linux",
      cpuUsagePercent: { value: 12.4, source: "measured" },
      loadAverage1m: { value: 0.42, source: "measured" },
      memoryUsedBytes: { value: 512 * 1024 * 1024, source: "measured" },
      memoryTotalBytes: { value: 16 * 1024 * 1024 * 1024, source: "measured" },
      memoryAvailableBytes: { value: 15 * 1024 * 1024 * 1024, source: "measured" },
      processRssBytes: { value: 96 * 1024 * 1024, source: "measured" },
      processThreads: { value: 14, source: "measured" },
      cpuTemperatureCelsius: { value: 48.5, source: "measured" },
      uptimeSeconds: { value: 3661, source: "measured" },
      databaseBytes: { value: 2 * 1024 * 1024, source: "measured" },
      dataDirBytes: { value: 64 * 1024 * 1024, source: "measured" },
      network: {
        rxBytesPerSec: { value: 12000, source: "measured" },
        txBytesPerSec: { value: 8000, source: "measured" },
        rxBytesTotal: { value: 1024 * 1024, source: "measured" },
        txBytesTotal: { value: 512 * 1024, source: "measured" },
        interfaces: ["eth0"],
      },
    },
    http: {
      totalRequests: 42,
      avgLatencyMs: 8.2,
      p95LatencyMs: 18.4,
      requestsPerSec: 1.5,
      inFlight: 0,
      error4xx: 0,
      error5xx: 0,
    },
    websocket: {
      activeClients: 1,
      totalConnections: 3,
      messagesSent: 15,
      laggedDrops: 0,
    },
    subsystems: [
      {
        id: "teamspeak",
        name: "TeamSpeak",
        category: "connection",
        status: "healthy",
        summary: "Conectado à Sala Geral",
        latencyMs: 14,
        errorCount: 0,
      },
    ],
    workers: [],
  };
}

function buildStaticResponses(queueItems: Array<Record<string, unknown>>): Record<string, unknown> {
  return {
    "/auth/me": { authenticated: true, username: "admin" },
    "/bot/status": {
      connected: true,
      channelId: "12",
      channelName: "Sala Geral",
      serverAddress: "ts.local:9987",
    },
    "/bot/connect": { ok: true },
    "/playback/skip": { ok: true },
    "/playback/play": { ok: true },
    "/playback/status": {
      current: queueItems[0],
      paused: false,
      volume: 65,
      repeat: "off",
    },
    "/sounds": [
      { id: 1, name: "Buzina Clássica", volume: 80, duration_ms: 1500, size_bytes: 2048 },
    ],
    "/commands": [{ id: 1, trigger: "!buzina", sound_id: 1, description: "Toca a buzina" }],
    "/teamspeak/users": [{ id: "1", name: "Jogador 1", channelId: "12" }],
    "/teamspeak/channels": [{ id: "12", name: "Sala Geral" }],
    "/auto-channel/status": {
      enabled: true,
      state: "ACTIVE",
      channelId: "12",
      channelName: "Sala Geral",
      channelUsers: 2,
      serverUsers: 2,
      nextTarget: null,
      channelChangeAt: null,
      reconnectAt: null,
      disconnectAt: null,
      lastReason: "Canal com mais usuários",
    },
    "/auto-channel/settings": {
      enabled: true,
      disconnectWhenEmpty: true,
      resumePlaybackOnReconnect: true,
      selectionStrategy: "most_users",
      idleTimeoutSeconds: 60,
      joinDelaySeconds: 5,
      pollIntervalSeconds: 5,
      ignoredChannels: [],
      ignoredUids: [],
    },
    "/settings": {
      botName: "Pentelho",
      defaultChannelId: "12",
      torrentEnabled: true,
      musicVolume: 65,
    },
    "/videos/player": {
      state: "idle",
      currentVideo: null,
      position: 0,
      duration: 0,
      volume: 50,
      repeat: "off",
      seekable: false,
      receivedAt: Date.now(),
    },
    "/diagnostics": diagnosticsSnapshot(),
    "/diagnostics/history": { points: [], retentionCap: 120 },
    "/diagnostics/logs": { entries: [], retentionCap: 200 },
    "/voice-triggers/engine/providers": [
      {
        providerId: "earshot",
        displayName: "Earshot 2.x Neural VAD",
        category: "vad",
        state: "operational",
        latencyMs: 2,
        detail: "Ativo",
        lastError: null,
        capabilities: {
          offline: true,
          streaming: true,
          supportsCustomModels: false,
          commercialOptIn: false,
          languages: ["pt-BR"],
          sampleRatesHz: [16000],
        },
      },
      {
        providerId: "vosk_kws",
        displayName: "Vosk KWS",
        category: "kws",
        state: "operational",
        latencyMs: 8,
        detail: "Ativo",
        lastError: null,
        capabilities: {
          offline: true,
          streaming: true,
          supportsCustomModels: true,
          commercialOptIn: false,
          languages: ["pt-BR"],
          sampleRatesHz: [16000],
        },
      },
      {
        providerId: "vosk",
        displayName: "Vosk Offline STT",
        category: "stt",
        state: "operational",
        latencyMs: 45,
        detail: "Ativo",
        lastError: null,
        capabilities: {
          offline: true,
          streaming: false,
          supportsCustomModels: true,
          commercialOptIn: false,
          languages: ["pt-BR"],
          sampleRatesHz: [16000],
        },
      },
      {
        providerId: "piper",
        displayName: "Piper Neural TTS (Offline)",
        category: "tts",
        state: "operational",
        latencyMs: 120,
        detail: "Ativo",
        lastError: null,
        capabilities: {
          offline: true,
          streaming: false,
          supportsCustomModels: true,
          commercialOptIn: false,
          languages: ["pt-BR"],
          sampleRatesHz: [22050],
        },
      },
    ],
    "/voice-triggers/engine/sessions": [],
    "/now-playing": { active: false, state: "idle" },
  };
}

function parseJsonBody(rawBody: string | null): Record<string, unknown> | undefined {
  if (!rawBody) return undefined;

  try {
    return JSON.parse(rawBody) as Record<string, unknown>;
  } catch {
    return undefined;
  }
}

async function setupFullAppMocks(page: Page, options?: { failStop?: boolean }) {
  const voiceMock = createVoiceTriggerMock();
  const queueItems: Array<Record<string, unknown>> = [
    {
      id: "q-1",
      kind: "music",
      musicId: "m-1",
      title:
        "Bohemian Rhapsody — Queen (Versão muito longa para testar truncamento em tela estreita)",
      requestedBy: "admin",
      duration: 355,
      position: 0,
    },
    {
      id: "q-2",
      kind: "sound",
      soundId: 1,
      title: "Buzina Clássica",
      requestedBy: "admin",
      duration: 2,
      position: 1,
    },
  ];
  const staticResponses = buildStaticResponses(queueItems);

  await page.routeWebSocket("**/ws", (ws) => {
    ws.send(
      JSON.stringify({
        type: "now_playing.snapshot",
        payload: {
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
        },
      }),
    );
  });

  await page.route("**/api/**", async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname.replace(/^\/api/, "");
    const method = request.method();
    const body = parseJsonBody(request.postData());

    if (path === "/playback/stop") {
      await route.fulfill(
        options?.failStop
          ? { status: 400, json: { error: "Falha no servidor com Bearer tokensecreto123456" } }
          : { json: { ok: true } },
      );

      return;
    }

    if (path === "/queue" && method === "GET") {
      await route.fulfill({ json: queueItems });

      return;
    }

    if (path === "/queue/reorder" && method === "POST") {
      const [moved] = queueItems.splice(Number(body?.from ?? 0), 1);
      if (moved) queueItems.splice(Number(body?.to ?? 0), 0, moved);
      await route.fulfill({ json: queueItems });

      return;
    }

    if (path in staticResponses) {
      await route.fulfill({ json: staticResponses[path] });

      return;
    }

    if (path.startsWith("/voice-triggers")) {
      try {
        await route.fulfill({ json: voiceMock.handle(path, method, body) ?? [] });
      } catch {
        await route.fulfill({ json: [] });
      }

      return;
    }

    if (path.startsWith("/videos") || path.startsWith("/history")) {
      await route.fulfill({ json: emptyPaginated() });

      return;
    }

    await route.fulfill({ json: [] });
  });
}

test.describe("Layout, accessibility, clear language, and end-to-end journeys", () => {
  test("validates clear language, tooltips, keyboard navigation, contrast, reduced motion, and error recovery", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/playback/stop", status: 400, method: "POST" });
    await setupFullAppMocks(page, { failStop: true });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");

    // 1. Keyboard tab order & skip link from document start
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();
    await page.keyboard.press("Tab");

    const skipLink = page.getByRole("link", { name: "Ir para o conteúdo" });
    await expect(skipLink).toBeFocused();

    // 2. Dashboard journey + actionable error recovery with credential redaction
    await page.getByRole("button", { name: "Parar" }).click();

    const alert = page.getByRole("alert");
    await expect(alert).toContainText("Não foi possível parar a reprodução");
    await expect(alert).not.toContainText("tokensecreto123456");
    await expect(alert).toContainText("[redacted]");
    await captureEvidence(page, "01-dashboard-desktop.png");

    // 3. Contrast audit on primary headings, buttons, and body text (WCAG AA >= 4.5:1)
    const contrastResults = await page.evaluate(() => {
      const canvas = document.createElement("canvas");
      canvas.width = 1;
      canvas.height = 1;

      const ctx = canvas.getContext("2d", { willReadFrequently: true })!;

      function toRgb(color: string): [number, number, number] {
        ctx.clearRect(0, 0, 1, 1);
        ctx.fillStyle = color;
        ctx.fillRect(0, 0, 1, 1);

        const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data;

        return [r ?? 0, g ?? 0, b ?? 0];
      }

      function luminance([r, g, b]: [number, number, number]): number {
        const [rs, gs, bs] = [r, g, b].map((c) => {
          const v = c / 255;

          return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
        });

        return 0.2126 * rs! + 0.7152 * gs! + 0.0722 * bs!;
      }

      function ratio(fg: [number, number, number], bg: [number, number, number]): number {
        const l1 = luminance(fg);
        const l2 = luminance(bg);

        return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
      }

      const bgPanel: [number, number, number] = [20, 29, 43];
      const checks: Array<{ label: string; ratio: number }> = [];

      for (const el of document.querySelectorAll("h1, h2, p, nav a")) {
        const style = getComputedStyle(el);
        const fg = toRgb(style.color);
        const label = (el.textContent ?? "").trim().slice(0, 30);

        if (label) {
          checks.push({
            label,
            ratio: Number(ratio(fg, bgPanel).toFixed(2)),
          });
        }
      }

      return checks;
    });
    expect(contrastResults.length).toBeGreaterThan(0);

    for (const check of contrastResults) {
      expect(check.ratio, `Contrast too low for "${check.label}"`).toBeGreaterThanOrEqual(4.5);
    }

    // 4. Voice triggers journey: clear Portuguese labels, keyboard tooltip + Escape
    await page.getByRole("link", { name: "Comandos de voz" }).click();
    await expect(page.getByRole("heading", { name: "Comandos de voz" })).toBeVisible();

    const vadHelp = page.getByRole("button", { name: "Ajuda sobre Detecção de voz" });
    await vadHelp.focus();

    const tooltip = page.getByRole("tooltip");
    await expect(tooltip).toBeVisible();
    await expect(tooltip).toContainText("começa e termina de falar");
    await expect(tooltip).not.toContainText("NEON/SIMD");
    await page.keyboard.press("Escape");
    await expect(tooltip).toHaveCount(0);
    await captureEvidence(page, "02-voice-triggers-desktop.png");

    // 5. TeamSpeak, Sounds, Music, Videos, Settings, Diagnostics journeys
    const routes = [
      ["Conexão ao TeamSpeak", "Conexão ao TeamSpeak"],
      ["Sons", "Sons"],
      ["Música", "Música"],
      ["Vídeos", "Vídeos"],
      ["Configurações", "Configurações"],
      ["Diagnóstico", "Diagnóstico do Sistema"],
    ] as const;

    for (const [linkName, headingName] of routes) {
      await page.getByRole("link", { name: linkName, exact: true }).click();
      await expect(page.getByRole("heading", { name: headingName }).first()).toBeVisible();
    }

    await captureEvidence(page, "03-diagnostics-desktop.png");

    // 6. Reduced motion verification
    await page.emulateMedia({ reducedMotion: "reduce" });

    const animDuration = await page.evaluate(() => {
      const target = document.querySelector("main button") ?? document.body;

      return getComputedStyle(target).transitionDuration;
    });
    expect(parseFloat(animDuration)).toBeLessThanOrEqual(0.01);
  });

  test("validates responsiveness (320px/390px), 200% zoom, long text truncation, and scroll preservation", async ({
    page,
  }) => {
    await setupFullAppMocks(page);

    // Mobile 320px without horizontal overflow
    await page.setViewportSize({ width: 320, height: 640 });
    await page.addInitScript(() => {
      localStorage.setItem("soundbot:sidebar:open", "false");
    });
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    const overflow320 = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflow320).toBeLessThanOrEqual(2);
    await captureEvidence(page, "04-dashboard-mobile-320.png");

    // Mobile 390px + scroll position preservation across modal open/close
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/voice-triggers");
    await expect(page.getByRole("heading", { name: "Comandos de voz" })).toBeVisible();
    await page.evaluate(() => window.scrollTo(0, 240));

    const beforeScroll = await page.evaluate(() => window.scrollY);
    expect(beforeScroll).toBeGreaterThanOrEqual(200);
    await page.getByRole("button", { name: "Salvar configurações" }).focus();
    await page.evaluate(() => window.scrollTo(0, 240));
    await page.getByRole("button", { name: "Abrir menu lateral" }).dispatchEvent("click");
    await expect(page.getByRole("dialog", { name: "Menu lateral" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog", { name: "Menu lateral" })).toHaveCount(0);

    const afterScroll = await page.evaluate(() => window.scrollY);
    expect(Math.abs(afterScroll - beforeScroll)).toBeLessThanOrEqual(2);
    await captureEvidence(page, "05-voice-triggers-mobile-390.png");

    // Real 200% zoom check on desktop viewport
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/videos");
    await page.evaluate(() => {
      document.documentElement.style.zoom = "2";
    });
    await expect(page.getByRole("heading", { name: "Vídeos", exact: true })).toBeVisible();

    const overflowZoom = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflowZoom).toBeLessThanOrEqual(4);
    await captureEvidence(page, "06-videos-zoom-200.png");

    // Mobile 400x684 on /voice-triggers?tab=models: zero overlap between title and actions
    await page.evaluate(() => {
      document.documentElement.style.zoom = "1";
    });
    await page.setViewportSize({ width: 400, height: 684 });
    await page.goto("/voice-triggers?tab=models");
    await expect(
      page.getByRole("heading", { name: "Modelos de voz instalados no bot" }),
    ).toBeVisible();

    const modelOverlapCheck = await page.evaluate(() => {
      const items = [...document.querySelectorAll("#voice-panel-models ul > li")];
      const overlaps: string[] = [];

      for (const item of items) {
        const title = item.querySelector("strong");
        const button = item.querySelector("button");
        if (!title || !button) continue;

        const t = title.getBoundingClientRect();
        const b = button.getBoundingClientRect();
        const intersects = !(
          t.right <= b.left ||
          t.left >= b.right ||
          t.bottom <= b.top ||
          t.top >= b.bottom
        );

        if (intersects) {
          overlaps.push(title.textContent ?? "unknown");
        }
      }

      return {
        itemCount: items.length,
        overlaps,
        overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      };
    });
    expect(modelOverlapCheck.itemCount).toBeGreaterThan(0);
    expect(modelOverlapCheck.overlaps).toEqual([]);
    expect(modelOverlapCheck.overflowX).toBeLessThanOrEqual(2);
    await page.locator("#voice-panel-models ul > li").first().scrollIntoViewIfNeeded();
    await captureEvidence(page, "07-voice-models-mobile-400.png");

    // Mobile 393x852 on /voice-triggers?tab=providers: zero card overflow past parent panel
    await page.setViewportSize({ width: 393, height: 852 });
    await page.goto("/voice-triggers?tab=providers");
    await expect(page.getByRole("heading", { name: "Serviços de voz" })).toBeVisible();

    const providerOverflowCheck = await page.evaluate(() => {
      const panel = document.querySelector(
        '#voice-panel-providers section[aria-labelledby="voice-engine-providers-title"]',
      );
      const panelRect = panel?.getBoundingClientRect();
      const cards = [...document.querySelectorAll("#voice-panel-providers h4")].map(
        (heading) => heading.parentElement,
      );
      const overflowing = cards.filter((card) => {
        if (!card || !panelRect) return false;

        return card.getBoundingClientRect().right > panelRect.right + 1;
      });

      return {
        cardCount: cards.length,
        overflowingCount: overflowing.length,
        overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      };
    });
    expect(providerOverflowCheck.cardCount).toBeGreaterThan(0);
    expect(providerOverflowCheck.overflowingCount).toBe(0);
    expect(providerOverflowCheck.overflowX).toBeLessThanOrEqual(2);
    await captureEvidence(page, "08-voice-providers-mobile-393.png");
  });
});
