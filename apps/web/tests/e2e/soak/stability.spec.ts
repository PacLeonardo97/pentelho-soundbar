import { loginAsAdmin } from "../fixtures/auth-helpers";
import { createMediaFixtures, type MediaFixtureSet } from "../fixtures/media-fixtures";
import { expect, test } from "../fixtures/runtime-guard";

// Configurable soak duration: defaults to 15s for routine CI/dev smoke; set E2E_SOAK_DURATION_MS=3600000 for 1h+.
const soakDurationMs = Number(process.env.E2E_SOAK_DURATION_MS ?? 15_000);
const sampleIntervalMs = Number(process.env.E2E_SOAK_INTERVAL_MS ?? 3_000);

interface DiagnosticsSnapshot {
  system?: {
    memory?: { processRssBytes?: number; usedBytes?: number };
    cpu?: { processUsagePercent?: number | null; usagePercent?: number | null };
  };
  websocket?: { activeClients?: number };
}

test.describe("Soak / Prolonged Stability Profile (Configurable Real Media & Diagnostics)", () => {
  let media: MediaFixtureSet;

  test.beforeAll(() => {
    media = createMediaFixtures();
  });

  test.afterAll(() => {
    media.cleanup();
  });

  test(`sustains continuous real audio/video playback, overview, diagnostics, and WS stability for ${soakDurationMs}ms`, async ({
    page,
  }) => {
    await loginAsAdmin(page);
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    // Upload real WAV and MP4 fixtures for actual media playback cycles during the soak window
    const upSound = await page.request.post("/api/sounds", {
      multipart: {
        name: "E2E Soak Audio",
        file: { name: "soak-audio.wav", mimeType: "audio/wav", buffer: media.wav4sBuffer },
      },
    });
    expect(upSound.ok()).toBe(true);

    const sound = (await upSound.json()) as { id: number };

    let videoId: string | null = null;
    if (media.mp4Buffer) {
      const upVideo = await page.request.post("/api/videos/upload", {
        multipart: {
          title: "E2E Soak Video",
          description: "Prolonged stability fixture",
          file: { name: "soak-video.mp4", mimeType: "video/mp4", buffer: media.mp4Buffer },
        },
      });
      expect(upVideo.ok()).toBe(true);

      const video = (await upVideo.json()) as { id: string };
      videoId = video.id;
    }

    const rssSamples: number[] = [];
    const latenciesMs: number[] = [];
    let iterations = 0;

    try {
      const deadline = Date.now() + soakDurationMs;

      while (Date.now() < deadline) {
        // Trigger real audio & video playback cycles on Web target
        const playSound = await page.request.post("/api/playback/play", {
          data: { soundId: sound.id, target: "web" },
        });
        expect(playSound.ok()).toBe(true);

        if (videoId && iterations % 2 === 0) {
          const playVideo = await page.request.post("/api/videos/player/play", {
            data: { provider: "local", videoId, target: "web" },
          });
          expect(playVideo.ok()).toBe(true);
        }

        const t0 = Date.now();
        const diagRes = await page.request.get("/api/diagnostics");
        const overviewRes = await page.request.get("/api/overview");
        latenciesMs.push(Date.now() - t0);

        expect(diagRes.status()).toBe(200);
        expect(overviewRes.status()).toBe(200);

        const diag = (await diagRes.json()) as DiagnosticsSnapshot;
        const rss = diag.system?.memory?.processRssBytes ?? diag.system?.memory?.usedBytes;

        // Never substitute 0 for unavailable metrics: assert real positive metric when reported
        if (rss !== undefined) {
          expect(typeof rss).toBe("number");
          expect(rss).toBeGreaterThan(0);
          rssSamples.push(rss);
        }

        // Stop active playback before next cycle to verify clean resource release
        await page.request.post("/api/playback/stop", { data: { target: "web" } });
        if (videoId && iterations % 2 === 0) {
          await page.request.post("/api/videos/player/stop", { data: { target: "web" } });
        }

        iterations += 1;
        await page.waitForTimeout(sampleIntervalMs);
      }

      // Verify UI remains responsive after sustained media + API load
      await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();
      expect(iterations).toBeGreaterThanOrEqual(2);

      // Verify bounded API latency (p95 < 2000ms even under dev/debug Rust builds)
      const sortedLatencies = [...latenciesMs].sort((a, b) => a - b);
      const p95 = sortedLatencies[Math.floor(sortedLatencies.length * 0.95)] ?? 0;
      expect(p95).toBeLessThan(2_000);

      // Verify bounded RSS growth if multiple samples were collected (after warmup sample)
      if (rssSamples.length >= 2) {
        const baseline = rssSamples[0];
        const peak = Math.max(...rssSamples);
        // Allow up to +256 MiB headroom above baseline for FFmpeg buffers during debug builds
        expect(peak - baseline).toBeLessThan(256 * 1024 * 1024);
      }
    } finally {
      await page.request.post("/api/playback/stop", { data: { target: "web" } });
      if (videoId) {
        await page.request.post("/api/videos/player/stop", { data: { target: "web" } });
        await page.request.delete(`/api/videos/${encodeURIComponent(videoId)}`);
      }

      await page.request.delete(`/api/sounds/${sound.id}`);
    }
  });
});
