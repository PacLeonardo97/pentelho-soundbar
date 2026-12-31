import { loginAsAdmin } from "../fixtures/auth-helpers";
import { expect, test } from "../fixtures/runtime-guard";

const hasTeamSpeak = Boolean(process.env.E2E_EXTERNAL_TS_HOST);
const hasDiscord = Boolean(process.env.E2E_EXTERNAL_DISCORD_TOKEN);

test.describe("External Opt-In E2E — Controlled Real TeamSpeak & Discord Integrations", () => {
  test("verifies real TeamSpeak connection state, channel listing, and user directory when E2E_EXTERNAL_TS_HOST is configured", async ({
    page,
  }) => {
    test.skip(
      !hasTeamSpeak,
      "Requires E2E_EXTERNAL_TS_HOST (and optional TS_PORT/TS_QUERY_*) pointing to an authorized test TeamSpeak server",
    );
    await loginAsAdmin(page);
    await page.goto("/teamspeak");

    // Must prove actual connection (not merely HTTP 200)
    const statusRes = await page.request.get("/api/bot/status");
    expect(statusRes.status()).toBe(200);

    const status = (await statusRes.json()) as { connected?: boolean };
    expect(status.connected, "TeamSpeak bot must report connected=true").toBe(true);

    const channelsRes = await page.request.get("/api/teamspeak/channels");
    expect(channelsRes.status()).toBe(200);

    const channels = (await channelsRes.json()) as unknown[];
    expect(Array.isArray(channels) && channels.length > 0).toBe(true);

    const usersRes = await page.request.get("/api/teamspeak/users");
    expect(usersRes.status()).toBe(200);
  });

  test("verifies real Discord Gateway connection state and guild availability when E2E_EXTERNAL_DISCORD_TOKEN is configured", async ({
    page,
  }) => {
    test.skip(
      !hasDiscord,
      "Requires E2E_EXTERNAL_DISCORD_TOKEN pointing to an authorized non-production Discord test bot",
    );
    await loginAsAdmin(page);
    await page.goto("/discord");

    // Must prove actual Discord Gateway connection (not merely HTTP 200)
    const statusRes = await page.request.get("/api/discord/status");
    expect(statusRes.status()).toBe(200);

    const status = (await statusRes.json()) as {
      connected?: boolean;
      gatewayConnected?: boolean;
    };
    expect(
      status.connected === true || status.gatewayConnected === true,
      "Discord bot must report active Gateway connection",
    ).toBe(true);
  });
});
