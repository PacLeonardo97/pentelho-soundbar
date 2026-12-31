import { loginAsAdmin } from "../fixtures/auth-helpers";
import { expect, test } from "../fixtures/runtime-guard";

const hasTeamSpeak = Boolean(process.env.E2E_EXTERNAL_TS_HOST);
const hasDiscord = Boolean(process.env.E2E_EXTERNAL_DISCORD_TOKEN);

test.describe("External Opt-In E2E — Controlled Real TeamSpeak & Discord Integrations", () => {
  test("verifies real TeamSpeak connection and directory listing when E2E_EXTERNAL_TS_HOST is configured", async ({
    page,
  }) => {
    test.skip(
      !hasTeamSpeak,
      "Requires E2E_EXTERNAL_TS_HOST pointing to an authorized test TeamSpeak server",
    );
    await loginAsAdmin(page);
    await page.goto("/teamspeak");

    const statusRes = await page.request.get("/api/bot/status");
    expect(statusRes.status()).toBe(200);

    const channelsRes = await page.request.get("/api/teamspeak/channels");
    expect(channelsRes.status()).toBe(200);
  });

  test("verifies real Discord bot connection when E2E_EXTERNAL_DISCORD_TOKEN is configured", async ({
    page,
  }) => {
    test.skip(
      !hasDiscord,
      "Requires E2E_EXTERNAL_DISCORD_TOKEN pointing to an authorized test Discord bot",
    );
    await loginAsAdmin(page);
    await page.goto("/discord");

    const statusRes = await page.request.get("/api/discord/status");
    expect(statusRes.status()).toBe(200);
  });
});
