import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  activityApiPrefix,
  activityStreamUrl,
  isTrustedDiscordOrigin,
  parseDiscordActivityContext,
} from "../../src/lib/discord-activity";
import { DiscordActivityPage } from "../../src/pages/activity";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("DiscordActivityPage and Embedded App helpers", () => {
  it("resolves /.proxy prefix inside Discord Activity iframe hostnames", () => {
    expect(activityApiPrefix("1234567890.discordsays.com")).toBe("/.proxy/api/activity");
    expect(activityApiPrefix("localhost")).toBe("/api/activity");
  });

  it("never embeds viewer tokens in the Activity stream URL", () => {
    expect(activityStreamUrl()).toBe("/api/activity/stream");
    expect(activityStreamUrl()).not.toContain("token=");
  });

  it("validates postMessage origins against strict HTTPS Discord allowlist", () => {
    expect(isTrustedDiscordOrigin("https://discord.com")).toBe(true);
    expect(isTrustedDiscordOrigin("https://ptb.discord.com")).toBe(true);
    expect(isTrustedDiscordOrigin("https://canary.discord.com")).toBe(true);
    expect(isTrustedDiscordOrigin("https://123456789.discordsays.com")).toBe(true);

    expect(isTrustedDiscordOrigin("")).toBe(false);
    expect(isTrustedDiscordOrigin("http://discord.com")).toBe(false);
    expect(isTrustedDiscordOrigin("https://evil.example.com")).toBe(false);
    expect(isTrustedDiscordOrigin("https://discord.com.evil.example")).toBe(false);
    expect(isTrustedDiscordOrigin("https://discordsays.com.evil.example")).toBe(false);
  });

  it("parses Discord Activity iframe query parameters only when complete", () => {
    expect(parseDiscordActivityContext("")).toBeNull();
    expect(
      parseDiscordActivityContext(
        "?frame_id=f1&instance_id=i1&guild_id=12345&channel_id=67890&platform=desktop",
      ),
    ).toEqual({
      frameId: "f1",
      instanceId: "i1",
      guildId: "12345",
      channelId: "67890",
      platform: "desktop",
    });
  });

  it("shows disabled notice when Discord Activity is not enabled on the server", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(JSON.stringify({ enabled: false }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    render(<DiscordActivityPage />);

    await waitFor(() => {
      expect(screen.getByText("Discord Activity desativada")).toBeInTheDocument();
    });
  });

  it("instructs opening inside Discord when Activity is enabled without iframe context", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(JSON.stringify({ enabled: true, clientId: "123456789012345678" }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      }),
    );

    render(<DiscordActivityPage />);

    await waitFor(() => {
      expect(screen.getByText("Abra pelo Discord")).toBeInTheDocument();
    });
  });
});
