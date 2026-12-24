import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import { mediaTargetLabel } from "../../src/lib/media-target";
import { applyPlaybackMessage } from "../../src/lib/playback-events";
import { affectedResources } from "../../src/lib/query-keys";
import type { PlaybackStatus } from "../../src/types/music";

describe("Discord and per-adapter realtime events", () => {
  it("updates /discord/status cache on discord.status WebSocket messages", () => {
    const client = new QueryClient();
    const payload = {
      enabled: true,
      connected: true,
      botUsername: "PentelhoBot",
      activeGuildId: "1",
      activeChannelId: "2",
      activeChannelName: "Geral",
      guilds: [],
      lastError: null,
    };

    applyPlaybackMessage(client, JSON.stringify({ type: "discord.status", payload }));
    expect(client.getQueryData(["/discord/status"])).toEqual(payload);
    expect(affectedResources("/discord/join")).toEqual(["/discord/status"]);
    client.clear();
  });

  it("updates per-adapter music and sound volumes without overwriting sibling adapters", () => {
    const client = new QueryClient();
    const initial: PlaybackStatus = {
      current: null,
      progressMs: 0,
      volume: 50,
      musicVolume: 20,
      soundVolumes: { teamspeak: 50, discord: 50, web: 50 },
      musicVolumes: { teamspeak: 20, discord: 20, web: 20 },
      paused: false,
      repeat: "off",
    };
    client.setQueryData(["/playback/status"], initial);

    applyPlaybackMessage(
      client,
      JSON.stringify({
        type: "playback.music_volume.changed",
        payload: { volume: 78, target: "discord" },
      }),
    );
    applyPlaybackMessage(
      client,
      JSON.stringify({
        type: "playback.volume.changed",
        payload: { volume: 64, target: "web" },
      }),
    );

    const updated = client.getQueryData<PlaybackStatus>(["/playback/status"]);
    expect(updated?.musicVolumes).toEqual({ teamspeak: 20, discord: 78, web: 20 });
    expect(updated?.musicVolume).toBe(20);
    expect(updated?.soundVolumes).toEqual({ teamspeak: 50, discord: 50, web: 64 });
    expect(updated?.volume).toBe(50);
    client.clear();
  });

  it("maps media target identifiers to clear Portuguese labels", () => {
    expect(mediaTargetLabel("teamspeak")).toBe("TeamSpeak");
    expect(mediaTargetLabel("discord")).toBe("Discord");
    expect(mediaTargetLabel("web")).toBe("Web");
    expect(mediaTargetLabel("browser")).toBe("Web");
    expect(mediaTargetLabel(undefined)).toBe("TeamSpeak");
  });
});
