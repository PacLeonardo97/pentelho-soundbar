import { execFileSync } from "node:child_process";

import { getBackendInfo, loginAsAdmin } from "../fixtures/auth-helpers";
import { createMediaFixtures, type MediaFixtureSet } from "../fixtures/media-fixtures";
import { expect, test } from "../fixtures/runtime-guard";

// Configurable soak duration: defaults to 15s for routine smoke; set E2E_SOAK_DURATION_MS=3600000 for 1h+.
const soakDurationMs = Number(process.env.E2E_SOAK_DURATION_MS ?? 15_000);
const sampleIntervalMs = Number(process.env.E2E_SOAK_INTERVAL_MS ?? 3_000);

interface MetricValue<T> {
  value: T | null;
  origin?: string;
}

interface DiagnosticsSnapshot {
  system?: {
    processRssBytes?: MetricValue<number>;
    memoryUsedBytes?: MetricValue<number>;
    cpuUsagePercent?: MetricValue<number>;
  };
  websocket?: { activeClients?: number };
}

/** Reads the exact process RSS (in bytes) of the soundbot-server PID via OS `ps` when /proc is absent (macOS). */
function readOsProcessRssBytes(pid: number | undefined): number | null {
  if (!pid) return null;

  try {
    const out = execFileSync("ps", ["-o", "rss=", "-p", String(pid)], {
      encoding: "utf8",
      timeout: 3_000,
    }).trim();
    const kib = Number(out);

    return Number.isFinite(kib) && kib > 0 ? kib * 1024 : null;
  } catch {
    return null;
  }
}

test.describe("Soak / Prolonged Stability Profile (Continuous Real Media & Separated Metrics)", () => {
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

    const backendInfo = (await getBackendInfo()) as { pid?: number };

    // Upload real WAV (4s) and MP4 (8s) fixtures for continuous overlapping playback
    const upSound = await page.request.post("/api/sounds", {
      multipart: {
        name: "E2E Soak Audio",
        file: { name: "soak-audio.wav", mimeType: "audio/wav", buffer: media.wav4sBuffer },
      },
    });
    expect(upSound.ok()).toBe(true);

    const sound = (await upSound.json()) as { id: number };

    expect(media.mp4Buffer, "ffmpeg must generate MP4 fixture for soak").not.toBeNull();

    const upVideo = await page.request.post("/api/videos/upload", {
      multipart: {
        title: "E2E Soak Video",
        description: "Continuous stability fixture",
        file: {
          name: "soak-video.mp4",
          mimeType: "video/mp4",
          buffer: media.mp4Buffer as Buffer,
        },
      },
    });
    expect(upVideo.ok()).toBe(true);

    const video = (await upVideo.json()) as { id: string };

    // Distinct metric series (never mix process RSS with system RAM or substitute 0 for unavailable metrics)
    const processRssSamples: number[] = [];
    const systemMemorySamples: number[] = [];
    const cpuSamples: number[] = [];
    const latenciesMs: number[] = [];
    let iterations = 0;

    try {
      // Start continuous video playback on Web target and keep it running across samples
      expect(
        (
          await page.request.post("/api/videos/player/play", {
            data: { provider: "local", videoId: video.id, target: "web" },
          })
        ).ok(),
      ).toBe(true);

      const deadline = Date.now() + soakDurationMs;

      while (Date.now() < deadline) {
        // Keep audio & video continuously active across the entire soak window
        expect(
          (
            await page.request.post("/api/playback/play", {
              data: { soundId: sound.id, target: "web" },
            })
          ).ok(),
        ).toBe(true);

        const videoStatus = (await (
          await page.request.get("/api/videos/player?target=web")
        ).json()) as { currentVideo?: unknown | null };
        if (!videoStatus.currentVideo) {
          expect(
            (
              await page.request.post("/api/videos/player/play", {
                data: { provider: "local", videoId: video.id, target: "web" },
              })
            ).ok(),
          ).toBe(true);
        }

        const t0 = Date.now();
        const diagRes = await page.request.get("/api/diagnostics");
        const overviewRes = await page.request.get("/api/overview");
        latenciesMs.push(Date.now() - t0);

        expect(diagRes.status()).toBe(200);
        expect(overviewRes.status()).toBe(200);

        const diag = (await diagRes.json()) as DiagnosticsSnapshot;

        // 1. Process RSS (same metric only: backend /proc/self/status or OS `ps -o rss=` for exact PID)
        const processRss =
          diag.system?.processRssBytes?.value ?? readOsProcessRssBytes(backendInfo.pid);
        expect(processRss, "Real process RSS bytes must be measured").not.toBeNull();
        expect(processRss as number).toBeGreaterThan(0);
        processRssSamples.push(processRss as number);

        // 2. System RAM (tracked strictly separately when reported by OS)
        const sysMem = diag.system?.memoryUsedBytes?.value;
        if (typeof sysMem === "number") {
          expect(sysMem).toBeGreaterThan(0);
          systemMemorySamples.push(sysMem);
        }

        // 3. CPU usage (tracked strictly separately when reported by OS)
        const cpu = diag.system?.cpuUsagePercent?.value;
        if (typeof cpu === "number") {
          expect(cpu).toBeGreaterThanOrEqual(0);
          cpuSamples.push(cpu);
        }

        iterations += 1;
        await page.waitForTimeout(sampleIntervalMs);
      }

      // Stop playback and verify clean release of active sessions
      expect(
        (await page.request.post("/api/playback/stop", { data: { target: "web" } })).ok(),
      ).toBe(true);
      expect(
        (await page.request.post("/api/videos/player/stop", { data: { target: "web" } })).ok(),
      ).toBe(true);

      const postStopVideo = (await (
        await page.request.get("/api/videos/player?target=web")
      ).json()) as { currentVideo?: unknown | null };
      expect(postStopVideo.currentVideo ?? null).toBeNull();

      // Verify UI remains responsive after sustained media + API load
      await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();
      expect(iterations).toBeGreaterThanOrEqual(2);

      // Verify bounded API latency (p95 < 2000ms even under debug Rust builds)
      const sortedLatencies = [...latenciesMs].sort((a, b) => a - b);
      const p95 = sortedLatencies[Math.floor(sortedLatencies.length * 0.95)] ?? 0;
      expect(p95).toBeLessThan(2_000);

      // Verify bounded process RSS growth across the continuous soak window
      expect(processRssSamples.length).toBeGreaterThanOrEqual(2);

      const baselineRss = processRssSamples[0];
      const peakRss = Math.max(...processRssSamples);
      expect(peakRss - baselineRss).toBeLessThan(256 * 1024 * 1024);

      // On Linux (/proc available), require real system RAM and CPU samples; never pass vacuous empty arrays
      if (process.platform === "linux") {
        expect(systemMemorySamples.length).toBeGreaterThanOrEqual(2);
        expect(cpuSamples.length).toBeGreaterThanOrEqual(2);
      }

      if (systemMemorySamples.length > 0) {
        expect(Math.min(...systemMemorySamples)).toBeGreaterThan(0);
      }

      if (cpuSamples.length > 0) {
        expect(Math.min(...cpuSamples)).toBeGreaterThanOrEqual(0);
      }
    } finally {
      await page.request.post("/api/playback/stop", { data: { target: "web" } });
      await page.request.post("/api/videos/player/stop", { data: { target: "web" } });
      await page.request.delete(`/api/videos/${encodeURIComponent(video.id)}`);
      await page.request.delete(`/api/sounds/${sound.id}`);
    }
  });
});
