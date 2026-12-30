import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";

import { api } from "../../src/lib/api";
import { isDebugMode, mayMockRequest } from "../../src/lib/api-policy";
import { applyPlaybackMessage } from "../../src/lib/playback-events";
import { affectedResources, queryKeys } from "../../src/lib/query-keys";
import { resourceOptions } from "../../src/lib/query-options";
import { computeReconnectDelay, connectRealtime } from "../../src/lib/realtime";
import { uploadVideo } from "../../src/lib/video-api";
import { isValidMagnetLink, parseMagnetLink } from "../../src/lib/video-validation";
import { createVideoMock } from "../../src/mocks/videoMock";
import { usePlaybackTimeline } from "../../src/state/playback-timeline";
import { useTorrentMetrics } from "../../src/state/torrent-metrics";

const createClient = () =>
  new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } });

describe("realtime, API policy, query keys, uploads, and mocks", () => {
  it("progress bursts preserve query entities and unrelated subscribers", () => {
    const client = createClient();
    const status = { current: { id: "music-1" }, progressMs: 0, musicVolume: 20 };
    client.setQueryData(["/playback/status"], status);
    client.setQueryData(["/videos/player"], { currentVideo: { id: "video-1" }, position: 0 });

    const observer = new QueryObserver(client, { queryKey: ["/playback/status"], enabled: false });
    let notifications = 0;
    const dispose = observer.subscribe(() => {
      notifications++;
    });
    const before = notifications;
    const cached = client.getQueryData(["/playback/status"]);

    for (let i = 1; i <= 500; i++) {
      applyPlaybackMessage(
        client,
        JSON.stringify({ type: "playback.progress", payload: { id: "music-1", progressMs: i } }),
      );
      applyPlaybackMessage(
        client,
        JSON.stringify({ type: "video:progress", payload: { videoId: "video-1", position: i } }),
      );
    }

    expect(notifications).toBe(before);
    expect(client.getQueryData(["/playback/status"])).toBe(cached);
    expect(usePlaybackTimeline.getState().music?.position).toBe(500);
    expect(usePlaybackTimeline.getState().video?.position).toBe(500);
    dispose();
    client.clear();
  });

  it("duplicate ticks retain references and malformed messages are ignored", () => {
    const client = createClient();
    usePlaybackTimeline.getState().musicTick("same", 10);

    const before = usePlaybackTimeline.getState();
    usePlaybackTimeline.getState().musicTick("same", 10);
    expect(usePlaybackTimeline.getState()).toBe(before);

    for (const raw of [
      "invalid",
      "null",
      "[]",
      "{}",
      '{"type":1}',
      JSON.stringify({ type: "playback.progress", payload: null }),
      JSON.stringify({ type: "video:progress", payload: { videoId: "x", position: "bad" } }),
    ]) {
      expect(() => applyPlaybackMessage(client, raw)).not.toThrow();
    }

    expect(usePlaybackTimeline.getState()).toBe(before);
    client.clear();
  });

  it("queue events invalidate all history pages without touching libraries", () => {
    const client = createClient();

    for (const key of [
      queryKeys.resource("/history?page=1&limit=20"),
      queryKeys.resource("/history?page=2&limit=20"),
      ["/sounds"],
      ["/playback/queue"],
    ]) {
      client.setQueryData(key, []);
    }

    applyPlaybackMessage(client, JSON.stringify({ type: "playback.queue.updated", payload: [] }));
    expect(
      client.getQueryState(queryKeys.resource("/history?page=1&limit=20"))?.isInvalidated,
    ).toBe(true);
    expect(
      client.getQueryState(queryKeys.resource("/history?page=2&limit=20"))?.isInvalidated,
    ).toBe(true);
    expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);
    expect(affectedResources("/sounds/1")).toEqual(["/sounds", "/overview"]);
    client.clear();
  });

  it("one WebSocket per client, controlled reconnect, active-only resync and cleanup", async () => {
    const sockets: FakeSocket[] = [];
    class FakeSocket {
      onopen: (() => void) | null = null;
      onclose: (() => void) | null = null;
      onmessage: (() => void) | null = null;
      onerror: (() => void) | null = null;
      closed = false;
      constructor() {
        sockets.push(this);
      }
      close() {
        this.closed = true;
      }
    }

    vi.stubGlobal("WebSocket", FakeSocket);
    vi.useFakeTimers();

    const client = createClient();
    client.setQueryData(["active"], 1);
    client.setQueryData(["inactive"], 1);

    const observer = new QueryObserver(client, {
      queryKey: ["active"],
      staleTime: Infinity,
      queryFn: () => 2,
    });
    const unsubscribe = observer.subscribe(() => {});

    try {
      const first = connectRealtime(client, { random: () => 0.5 });
      const second = connectRealtime(client, { random: () => 0.5 });
      vi.advanceTimersByTime(1);
      expect(sockets).toHaveLength(1);
      sockets[0].onopen?.();
      first();
      expect(sockets[0].closed).toBe(false);
      sockets[0].onclose?.();
      vi.advanceTimersByTime(999);
      expect(sockets).toHaveLength(1);
      vi.advanceTimersByTime(1);
      expect(sockets).toHaveLength(2);
      sockets[1].onopen?.();
      await Promise.resolve();
      await Promise.resolve();
      expect(client.getQueryState(["inactive"])?.isInvalidated).toBe(false);
      expect(client.getQueryData(["active"])).toBe(2);
      second();
      expect(sockets[1].closed).toBe(true);
      expect(sockets[1].onmessage).toBeNull();
      vi.advanceTimersByTime(60_000);
      expect(sockets).toHaveLength(2);
    } finally {
      unsubscribe();
      client.clear();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("WebSocket sequencing detects duplicates, gaps, server restarts, Lagged resync, jitter and 1008 auth close", () => {
    expect(computeReconnectDelay(0, () => 0)).toBe(750);
    expect(computeReconnectDelay(0, () => 0.5)).toBe(1000);
    expect(computeReconnectDelay(0, () => 1)).toBe(1250);
    expect(computeReconnectDelay(10, () => 1)).toBe(30_000);

    const sockets: Array<{
      readyState: number;
      sent: string[];
      onopen: (() => void) | null;
      onclose: ((ev?: { code: number }) => void) | null;
      onmessage: ((ev: { data: string }) => void) | null;
      onerror: (() => void) | null;
      send: (d: string) => void;
      close: () => void;
    }> = [];
    class FakeSocket {
      static OPEN = 1;
      readyState = 1;
      sent: string[] = [];
      onopen: (() => void) | null = null;
      onclose: ((ev?: { code: number }) => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      onerror: (() => void) | null = null;
      constructor() {
        sockets.push(this);
      }
      send(d: string) {
        this.sent.push(d);
      }
      close() {
        this.readyState = 3;
      }
    }
    vi.useFakeTimers();
    vi.stubGlobal("WebSocket", FakeSocket);

    const client = new QueryClient();
    client.setQueryData(["/overview"], { v: 1 });
    client.setQueryData(["/sounds"], []);

    const unsub = client.getQueryCache().subscribe(() => {});
    const observer = new QueryObserver(client, {
      queryKey: ["/overview"],
      queryFn: () => Promise.resolve({ v: 2 }),
      enabled: false,
    });
    const unsubObs = observer.subscribe(() => {});

    try {
      const stop = connectRealtime(client, { random: () => 0.5 });
      vi.advanceTimersByTime(1);
      expect(sockets).toHaveLength(1);
      sockets[0].onopen?.();

      // Bootstrap ready sets epoch and per-topic topicSeqs
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 0,
          epoch: "epoch-a",
          topic: "system",
          type: "system.ready",
          payload: { epoch: "epoch-a", topicSeqs: { bot: 10, queue: 4 } },
          at: new Date().toISOString(),
        }),
      });

      // Duplicate seq (<= 10 on topic bot) is ignored
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 10,
          epoch: "epoch-a",
          topic: "bot",
          type: "sound.created",
          payload: {},
          at: new Date().toISOString(),
        }),
      });
      expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);

      // Gap (10 -> 12 on topic bot): buffers seq 12 WITHOUT advancing cursor prematurely
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 12,
          epoch: "epoch-a",
          topic: "bot",
          type: "sound.created",
          payload: {},
          at: new Date().toISOString(),
        }),
      });
      expect(
        sockets[0].sent.some(
          (m) =>
            m.includes('"op":"resync"') &&
            m.includes('"topic":"bot"') &&
            m.includes('"lastSeq":10'),
        ),
      ).toBe(true);
      // seq 12 is buffered until seq 11 replay arrives, so /sounds is NOT invalidated yet
      expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);

      // Replayed seq 11 arrives -> applies seq 11 AND drains buffered seq 12 in order!
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 11,
          epoch: "epoch-a",
          topic: "bot",
          type: "bot.status",
          payload: { connected: true },
          at: new Date().toISOString(),
        }),
      });
      expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(true);

      // Server restart (epoch change) invalidates active queries
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 0,
          epoch: "epoch-b",
          topic: "system",
          type: "system.ready",
          payload: { epoch: "epoch-b", topicSeqs: { bot: 1 } },
          at: new Date().toISOString(),
        }),
      });
      expect(client.getQueryState(["/overview"])?.isInvalidated).toBe(true);

      // Close 1008 (unauthorized) stops reconnection attempts
      sockets[0].onclose?.({ code: 1008 });
      vi.advanceTimersByTime(60_000);
      expect(sockets).toHaveLength(1);
      stop();
    } finally {
      unsubObs();
      unsub();
      client.clear();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("distinguishes explicit seq 0 from unknown cursor and recovers incomplete resync buffers", () => {
    const sockets: Array<{
      readyState: number;
      sent: string[];
      onopen: (() => void) | null;
      onclose: ((ev?: { code: number }) => void) | null;
      onmessage: ((ev: { data: string }) => void) | null;
      onerror: (() => void) | null;
      send: (d: string) => void;
      close: () => void;
    }> = [];
    class FakeSocket {
      static OPEN = 1;
      readyState = 1;
      sent: string[] = [];
      onopen: (() => void) | null = null;
      onclose: ((ev?: { code: number }) => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      onerror: (() => void) | null = null;
      constructor() {
        sockets.push(this);
      }
      send(d: string) {
        this.sent.push(d);
      }
      close() {
        this.readyState = 3;
      }
    }
    vi.useFakeTimers();
    vi.stubGlobal("WebSocket", FakeSocket);

    const client = new QueryClient();
    client.setQueryData(["/sounds"], []);
    client.setQueryData(["/commands"], []);
    try {
      const stop = connectRealtime(client, { random: () => 0.5 });
      vi.advanceTimersByTime(1);
      sockets[0].onopen?.();

      // Server explicitly initializes topic `bot` at seq 0
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 0,
          epoch: "epoch-z",
          topic: "system",
          type: "system.ready",
          payload: { epoch: "epoch-z", topicSeqs: { bot: 0 } },
          at: new Date().toISOString(),
        }),
      });

      // Receiving seq 3 after explicit seq 0 MUST detect a gap and request resync from lastSeq: 0
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 3,
          epoch: "epoch-z",
          topic: "bot",
          type: "sound.created",
          payload: {},
          at: new Date().toISOString(),
        }),
      });
      expect(
        sockets[0].sent.some(
          (m) =>
            m.includes('"op":"resync"') && m.includes('"topic":"bot"') && m.includes('"lastSeq":0'),
        ),
      ).toBe(true);
      expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);

      // Incomplete resync_complete (missing seq 1 & 2) MUST trigger fallback snapshot resync instead of trapping seq 3
      sockets[0].onmessage?.({
        data: JSON.stringify({
          v: 1,
          seq: 0,
          epoch: "epoch-z",
          topic: "system",
          type: "system.resync_complete",
          payload: { topic: "bot", seq: 0, epoch: "epoch-z", snapshotApplied: false },
          at: new Date().toISOString(),
        }),
      });
      expect(
        sockets[0].sent.some(
          (m) =>
            m.includes('"op":"resync"') &&
            !m.includes('"topic"') &&
            m.includes('"epoch":"epoch-z"'),
        ),
      ).toBe(true);

      // Subsequent replayed 1 and 2 drain buffered 3 cleanly
      for (const [seq, type] of [
        [1, "bot.status"],
        [2, "command.created"],
      ] as const) {
        sockets[0].onmessage?.({
          data: JSON.stringify({
            v: 1,
            seq,
            epoch: "epoch-z",
            topic: "bot",
            type,
            payload: {},
            at: new Date().toISOString(),
          }),
        });
      }

      expect(client.getQueryState(["/commands"])?.isInvalidated).toBe(true);
      expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(true);
      stop();
    } finally {
      client.clear();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("development mocks support authentication and all resource mutations", () => {
    expect(mayMockRequest("/auth/login", "POST")).toBe(true);
    expect(mayMockRequest("/auth/logout", "POST")).toBe(true);
    expect(mayMockRequest("/settings", "GET")).toBe(true);
    expect(mayMockRequest("/music/queue", "POST")).toBe(true);
    expect(mayMockRequest("/auto-channel/settings", "PATCH")).toBe(true);
  });

  it("failed writes are never replayed and abort signals reach fetch", async () => {
    let requests = 0;
    vi.stubGlobal("fetch", async () => {
      requests++;
      throw new Error("offline");
    });

    try {
      await expect(api("/music/queue", "POST", { url: "example" })).rejects.toThrow(/offline/);
      expect(requests).toBe(1);

      const controller = new AbortController();
      let signal: AbortSignal | null | undefined;
      vi.stubGlobal("fetch", async (_url: unknown, options?: RequestInit) => {
        signal = options?.signal;
        throw new DOMException("cancelled", "AbortError");
      });

      controller.abort();
      await expect(
        api("/videos", "GET", undefined, { signal: controller.signal }),
      ).rejects.toMatchObject({ name: "AbortError" });
      expect(signal).toBe(controller.signal);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("paginated requests retain content while the next page is loading", async () => {
    const client = createClient();
    const first = { data: [{ id: 1 }], meta: { page: 1 } };
    client.setQueryData(queryKeys.resource("/history?page=1&limit=20"), first);

    const observer = new QueryObserver(client, resourceOptions("/history?page=1&limit=20"));
    const unsubscribe = observer.subscribe(() => {});
    let finish: ((response: Response) => void) | undefined;
    vi.stubGlobal(
      "fetch",
      () =>
        new Promise<Response>((resolve) => {
          finish = resolve;
        }),
    );

    try {
      observer.setOptions(resourceOptions("/history?page=2&limit=20"));
      expect(observer.getCurrentResult().data).toBe(first);
      expect(observer.getCurrentResult().isPlaceholderData).toBe(true);
      expect(observer.getCurrentResult().isPending).toBe(false);

      const next = { data: [{ id: 2 }], meta: { page: 2 } };
      finish?.(
        new Response(JSON.stringify(next), { headers: { "content-type": "application/json" } }),
      );
      await observer.refetch();
      expect(observer.getCurrentResult().data).toEqual(next);
      expect(observer.getCurrentResult().isPlaceholderData).toBe(false);
    } finally {
      vi.unstubAllGlobals();
      unsubscribe();
      client.clear();
    }
  });

  it("canonical query keys preserve filters and distinguish pages", () => {
    expect(queryKeys.resource("/history?page=1&limit=20")).toEqual(
      queryKeys.resource("/history?limit=20&page=1"),
    );
    expect(queryKeys.videoSearch("trailer", "local", 1)).not.toEqual(
      queryKeys.videoSearch("trailer", "youtube", 1),
    );
    expect(queryKeys.videoLibrary(1)).not.toEqual(queryKeys.videoLibrary(2));
  });

  it("upload cancellation removes listeners and does not replay the request", async () => {
    const requests: UploadRequest[] = [];
    class UploadRequest {
      upload = {};
      onabort: (() => void) | null = null;
      onerror: (() => void) | null = null;
      constructor() {
        requests.push(this);
      }
      open() {}
      send() {}
      abort() {
        this.onabort?.();
      }
    }

    vi.stubGlobal("XMLHttpRequest", UploadRequest);

    const controller = new AbortController();
    const addSpy = vi.spyOn(controller.signal, "addEventListener");
    const removeSpy = vi.spyOn(controller.signal, "removeEventListener");

    try {
      const request = uploadVideo({
        file: new File(["fixture"], "sample.mp4"),
        title: "Sample",
        description: "",
        signal: controller.signal,
        onProgress: () => {},
      });
      expect(addSpy).toHaveBeenCalledWith("abort", expect.any(Function), { once: true });
      controller.abort();
      await expect(request).rejects.toMatchObject({ name: "AbortError" });
      expect(removeSpy).toHaveBeenCalledWith("abort", expect.any(Function));
      expect(requests).toHaveLength(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("StrictMode setup cleanup setup leaves one live WebSocket", () => {
    const sockets: FakeSocket[] = [];
    class FakeSocket {
      constructor() {
        sockets.push(this);
      }
      close() {}
    }

    vi.stubGlobal("WebSocket", FakeSocket);
    vi.useFakeTimers();

    const client = createClient();

    try {
      const discard = connectRealtime(client);
      discard();

      const release = connectRealtime(client);
      vi.advanceTimersByTime(1);
      expect(sockets).toHaveLength(1);
      release();
      vi.advanceTimersByTime(60_000);
      expect(sockets).toHaveLength(1);
    } finally {
      client.clear();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("video lifecycle refreshes every unified history page, but progress does not", () => {
    const client = createClient();
    const keys = [
      queryKeys.resource("/history?page=1&limit=20"),
      queryKeys.resource("/history?page=2&limit=20&kind=video"),
    ];

    for (const key of [...keys, ["/sounds"]]) {
      client.setQueryData(key, []);
    }

    applyPlaybackMessage(
      client,
      JSON.stringify({ type: "video:progress", payload: { videoId: "video", position: 10 } }),
    );

    for (const key of keys) {
      expect(client.getQueryState(key)?.isInvalidated).toBe(false);
    }

    applyPlaybackMessage(client, JSON.stringify({ type: "video:ended", payload: { id: "video" } }));

    for (const key of keys) {
      expect(client.getQueryState(key)?.isInvalidated).toBe(true);
    }

    expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);
    client.clear();
  });

  it("torrent metric bursts stay isolated in Zustand and clear on stop", () => {
    const client = createClient();
    const status = { state: "playing", currentVideo: { id: "tor-1", provider: "torrent" } };
    client.setQueryData(["/videos/player"], status);
    client.setQueryData(["/videos/queue"], { data: [], meta: { total: 0 } });

    const observer = new QueryObserver(client, { queryKey: ["/videos/player"], enabled: false });
    let notifications = 0;
    const dispose = observer.subscribe(() => {
      notifications++;
    });
    const before = notifications;

    for (let i = 1; i <= 200; i++) {
      applyPlaybackMessage(
        client,
        JSON.stringify({
          type: "video:torrent",
          payload: {
            videoId: "tor-1",
            peers: 5,
            downloadBytesPerSecond: i * 1024,
            receivedBytes: i * 4096,
            bufferBytes: 65536,
            bufferSeconds: null,
            temporaryBytes: 64,
            cacheBytes: 131072,
            swarm: "connected",
          },
        }),
      );
    }

    expect(notifications).toBe(before);
    expect(client.getQueryData(["/videos/player"])).toBe(status);
    expect(client.getQueryState(["/videos/queue"])?.isInvalidated).toBe(false);
    expect(useTorrentMetrics.getState().videoId).toBe("tor-1");
    expect(useTorrentMetrics.getState().metrics?.peers).toBe(5);

    applyPlaybackMessage(client, JSON.stringify({ type: "video:stopped", payload: {} }));
    expect(useTorrentMetrics.getState().videoId).toBeNull();
    expect(useTorrentMetrics.getState().metrics).toBeNull();
    dispose();
    client.clear();
  });

  it("video mock supports paginated torrent resolution and queueing without touching local library", () => {
    const mock = createVideoMock();
    const beforeLibrary = (mock.handle("/videos", "GET") as { meta: { total: number } }).meta.total;
    const resolved = mock.handle("/videos/torrent/resolve?page=1&limit=1", "POST", {
      magnet: `magnet:?xt=urn:btih:${"c".repeat(40)}`,
    }) as {
      resolutionId: string;
      files: { data: unknown[]; meta: { total: number; hasNextPage: boolean } };
    };
    expect(resolved.files.data).toHaveLength(1);
    expect(resolved.files.meta.total).toBe(2);
    expect(resolved.files.meta.hasNextPage).toBe(true);

    const page2 = mock.handle(
      `/videos/torrent/resolutions/${resolved.resolutionId}/files?page=2&limit=1`,
      "GET",
    ) as { data: Array<{ index: number }> };
    expect(page2.data).toHaveLength(1);
    expect(page2.data[0].index).toBe(1);

    const queued = mock.handle("/videos/queue", "POST", {
      provider: "torrent",
      resolutionId: resolved.resolutionId,
      fileIndex: 1,
      title: "Mock Torrent",
    }) as { video: { provider: string; title: string } };
    expect(queued.video.provider).toBe("torrent");
    expect(queued.video.title).toBe("Mock Torrent");
    expect((mock.handle("/videos", "GET") as { meta: { total: number } }).meta.total).toBe(
      beforeLibrary,
    );
  });

  it("frontend magnet validation accepts conventional magnet links with optional/unknown params and rejects invalid ones", () => {
    const bbb =
      "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F&xs=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2Fbig-buck-bunny.torrent";
    const parsed = parseMagnetLink(bbb);
    expect(parsed?.infoHash).toBe("dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c");
    expect(parsed?.name).toBe("Big Buck Bunny");
    expect(isValidMagnetLink(`${bbb}&unknown_param=1&x.pe=8.8.8.8:6881`)).toBe(true);
    expect(isValidMagnetLink("magnet:?xt=urn:btih:3WBFL3G4PSRV7MF3QEJSHW6QMW5B63I4")).toBe(true);

    const malformedTrackers =
      "magnet:?xt=urn:btih:d9d861b34ba077a28451c0bd7359b68ca19cec53&dn=Homem-AranhaUmNovoDia.2026.1080p.WEB-DL.x264.DUAL.5.1&xl=3784908073&tr=udptracker.openbittorrent.com80announce&tr=udptracker.opentrackr.org1337announce&tr=udptracker.btzoo.eu80announce";
    const parsedMalformed = parseMagnetLink(malformedTrackers);
    expect(parsedMalformed?.infoHash).toBe("d9d861b34ba077a28451c0bd7359b68ca19cec53");
    expect(parsedMalformed?.name).toBe("Homem-AranhaUmNovoDia.2026.1080p.WEB-DL.x264.DUAL.5.1");
    expect(isValidMagnetLink(malformedTrackers)).toBe(true);

    for (const invalid of [
      "",
      "https://example.org/video.mp4",
      "magnet:?dn=NoHash",
      "magnet:?xt=urn:btih:short",
      `magnet:?xt=urn:btih:${"a".repeat(40)}&xt=urn:btih:${"b".repeat(40)}`,
    ]) {
      expect(isValidMagnetLink(invalid), invalid).toBe(false);
    }
  });

  it("unified queue events refresh /queue without progress bursts invalidating it", () => {
    const client = new QueryClient();
    client.setQueryData(["/queue"], []);
    client.setQueryData(["/sounds"], [{ id: 1 }]);
    client.setQueryData(["/videos", 1], { data: [], meta: { total: 0 } });

    for (let i = 0; i < 30; i++) {
      applyPlaybackMessage(
        client,
        JSON.stringify({ type: "video:progress", payload: { videoId: "v1", position: i } }),
      );
      applyPlaybackMessage(
        client,
        JSON.stringify({ type: "playback.progress", payload: { id: "s1", progressMs: i * 100 } }),
      );
    }

    expect(client.getQueryState(["/queue"])?.isInvalidated).toBe(false);

    applyPlaybackMessage(client, JSON.stringify({ type: "queue.updated", payload: {} }));
    expect(client.getQueryState(["/queue"])?.isInvalidated).toBe(true);
    expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);
    expect(client.getQueryState(["/videos", 1])?.isInvalidated).toBe(false);
  });

  it("settings.updated invalidates only /settings without touching unrelated queries", () => {
    const client = new QueryClient();
    client.setQueryData(["/settings"], { botName: "Old", torrentEnabled: false });
    client.setQueryData(["/sounds"], [{ id: 1 }]);
    client.setQueryData(["/queue"], []);

    applyPlaybackMessage(
      client,
      JSON.stringify({
        type: "settings.updated",
        payload: { botName: "New", torrentEnabled: true },
      }),
    );
    expect(client.getQueryState(["/settings"])?.isInvalidated).toBe(true);
    expect(client.getQueryState(["/sounds"])?.isInvalidated).toBe(false);
    expect(client.getQueryState(["/queue"])?.isInvalidated).toBe(false);
  });

  it("DEBUG=TRUE enables development mocks", () => {
    expect(isDebugMode("TRUE", true)).toBe(true);
  });

  it("DEBUG=true enables development mocks", () => {
    expect(isDebugMode("true", true)).toBe(true);
  });

  it("DEBUG cannot enable mocks in production", () => {
    expect(isDebugMode("TRUE", false)).toBe(false);
    expect(isDebugMode("false", true)).toBe(false);
    expect(isDebugMode(undefined, true)).toBe(false);
  });
});
