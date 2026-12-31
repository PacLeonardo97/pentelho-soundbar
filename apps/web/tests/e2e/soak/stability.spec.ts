import { loginAsAdmin } from "../fixtures/auth-helpers";
import { expect, test } from "../fixtures/runtime-guard";

const soakDurationMs = Number(process.env.E2E_SOAK_DURATION_MS ?? 10_000);
const pollIntervalMs = Number(process.env.E2E_SOAK_POLL_MS ?? 2_000);

test.describe("Soak E2E — Configurable Prolonged Stability & Resource Monitoring", () => {
  test(`sustains continuous overview/diagnostics/WS stability for ${soakDurationMs}ms without memory or session leaks`, async ({
    page,
  }) => {
    await loginAsAdmin(page);
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Visão geral" })).toBeVisible();

    const samples: Array<{ rssBytes: number; wsClients: number; p95Ms: number }> = [];
    const deadline = Date.now() + soakDurationMs;

    while (Date.now() < deadline) {
      const t0 = Date.now();
      const overviewRes = await page.request.get("/api/overview");
      expect(overviewRes.status()).toBe(200);

      const diagRes = await page.request.get("/api/diagnostics");
      expect(diagRes.status()).toBe(200);

      const diag = (await diagRes.json()) as {
        system?: { processRssBytes?: { value?: number } };
        ws?: { activeClients?: number };
        http?: { p95LatencyMs?: number };
      };
      samples.push({
        rssBytes: diag.system?.processRssBytes?.value ?? 0,
        wsClients: diag.ws?.activeClients ?? 0,
        p95Ms: diag.http?.p95LatencyMs ?? Date.now() - t0,
      });

      const remaining = deadline - Date.now();
      if (remaining > 0) {
        await page.waitForTimeout(Math.min(pollIntervalMs, remaining));
      }
    }

    expect(samples.length).toBeGreaterThanOrEqual(2);

    const first = samples[0];
    const last = samples[samples.length - 1];

    // Active WebSocket client count must not grow unboundedly across soak duration
    expect(last.wsClients).toBeLessThanOrEqual(Math.max(first.wsClients + 2, 4));
    if (first.rssBytes > 0 && last.rssBytes > 0) {
      // Allow reasonable warm growth, flag runaway memory leak (>2.5x initial RSS)
      expect(last.rssBytes).toBeLessThan(first.rssBytes * 2.5);
    }
  });
});
