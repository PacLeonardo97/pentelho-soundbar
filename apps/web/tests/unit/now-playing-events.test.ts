import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { applyPlaybackMessage } from "../../src/lib/playback-events";
import { queryKeys } from "../../src/lib/query-keys";
import type { NowPlayingSnapshot } from "../../src/types/nowPlaying";

function makeSnapshot(overrides: Partial<NowPlayingSnapshot> = {}): NowPlayingSnapshot {
  return {
    active: true,
    sessionId: "sess-1",
    mediaType: "music",
    state: "playing",
    title: "Bohemian Rhapsody",
    artist: "Queen",
    album: "A Night at the Opera",
    source: "youtube",
    requestedBy: "admin",
    positionMs: 1_000,
    durationMs: 355_000,
    hasVideo: false,
    listeners: 1,
    transport: {
      kind: "http_ogg_opus",
      streamUrl: "/api/now-playing/stream?sessionId=sess-1",
      mimeType: "audio/ogg; codecs=opus",
      audioCodec: "opus",
      sampleRateHz: 48_000,
      channels: 2,
    },
    startedAt: "2026-12-17T02:00:00.000Z",
    updatedAt: "2026-12-17T02:00:10.000Z",
    ...overrides,
  };
}

let client: QueryClient;

beforeEach(() => {
  client = new QueryClient();
});

afterEach(() => {
  client.clear();
});

describe("Now Playing WebSocket event reconciliation", () => {
  it("applies started, updated, progress, error and ended events into the query cache", () => {
    const started = makeSnapshot();
    applyPlaybackMessage(client, JSON.stringify({ type: "now_playing.started", payload: started }));
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.sessionId).toBe("sess-1");

    applyPlaybackMessage(
      client,
      JSON.stringify({
        type: "playback.progress",
        payload: { progressMs: 14_500, durationMs: 355_000 },
      }),
    );
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.positionMs).toBe(14_500);

    const paused = makeSnapshot({
      state: "paused",
      updatedAt: "2026-12-17T02:00:15.000Z",
    });
    applyPlaybackMessage(client, JSON.stringify({ type: "now_playing.updated", payload: paused }));
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.state).toBe("paused");

    const errorSnapshot = makeSnapshot({
      active: false,
      sessionId: null,
      mediaType: null,
      state: "error",
      title: null,
      source: null,
      requestedBy: null,
      positionMs: null,
      durationMs: null,
      listeners: 0,
      transport: null,
      startedAt: null,
      updatedAt: "2026-12-17T02:00:20.000Z",
    });
    applyPlaybackMessage(
      client,
      JSON.stringify({
        type: "now_playing.error",
        payload: { error: "Falha no streaming", snapshot: errorSnapshot },
      }),
    );

    const cachedError = client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying);
    expect(cachedError?.state).toBe("error");
    expect(cachedError?.error).toBe("Falha no streaming");

    const ended = makeSnapshot({
      active: false,
      sessionId: null,
      mediaType: null,
      state: "idle",
      title: null,
      source: null,
      requestedBy: null,
      positionMs: null,
      durationMs: null,
      listeners: 0,
      transport: null,
      startedAt: null,
      updatedAt: "2026-12-17T02:00:25.000Z",
    });
    applyPlaybackMessage(client, JSON.stringify({ type: "now_playing.ended", payload: ended }));
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.state).toBe("idle");
  });

  it("discards obsolete events with older timestamps or mismatched sessionId", () => {
    const current = makeSnapshot({
      sessionId: "sess-2",
      title: "Track 2",
      updatedAt: "2026-12-17T02:05:00.000Z",
    });
    applyPlaybackMessage(client, JSON.stringify({ type: "now_playing.started", payload: current }));

    // Older timestamp from previous session must be discarded.
    const staleUpdate = makeSnapshot({
      sessionId: "sess-1",
      title: "Track 1",
      state: "paused",
      updatedAt: "2026-12-17T02:04:59.000Z",
    });
    applyPlaybackMessage(
      client,
      JSON.stringify({ type: "now_playing.updated", payload: staleUpdate }),
    );
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.sessionId).toBe("sess-2");
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.state).toBe("playing");

    // Ended event carrying an obsolete sessionId at the same timestamp must not clear sess-2.
    const staleEnded = makeSnapshot({
      active: false,
      sessionId: "sess-1",
      state: "idle",
      transport: null,
      updatedAt: "2026-12-17T02:05:00.000Z",
    });
    applyPlaybackMessage(
      client,
      JSON.stringify({ type: "now_playing.ended", payload: staleEnded }),
    );
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.active).toBe(true);
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.sessionId).toBe("sess-2");
  });

  it("resynchronizes authoritatively on now_playing.snapshot after WebSocket reconnect", () => {
    const active = makeSnapshot({
      sessionId: "sess-before-disconnect",
      title: "Track Before Disconnect",
      updatedAt: "2026-12-17T02:10:00.000Z",
    });
    applyPlaybackMessage(client, JSON.stringify({ type: "now_playing.started", payload: active }));
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.active).toBe(true);

    // Server sends authoritative idle snapshot upon reconnect even if timestamp equals previous.
    const reconnectIdle = makeSnapshot({
      active: false,
      sessionId: null,
      mediaType: null,
      state: "idle",
      title: null,
      transport: null,
      positionMs: null,
      durationMs: null,
      updatedAt: "2026-12-17T02:10:00.000Z",
    });
    applyPlaybackMessage(
      client,
      JSON.stringify({ type: "now_playing.snapshot", payload: reconnectIdle }),
    );
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.active).toBe(false);
    expect(client.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying)?.state).toBe("idle");
  });
});
