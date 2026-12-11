import assert from "node:assert/strict";
import { test } from "node:test";

import { QueryClient, QueryObserver } from "@tanstack/react-query";

import { api } from "../src/lib/api.ts";
import { isDebugMode, mayMockRequest } from "../src/lib/api-policy.ts";
import { applyPlaybackMessage } from "../src/lib/playback-events.ts";
import { affectedResources, queryKeys } from "../src/lib/query-keys.ts";
import { connectRealtime } from "../src/lib/realtime.ts";
import { isValidMagnetLink, parseMagnetLink } from "../src/lib/video-validation.ts";
import { createVideoMock } from "../src/mocks/videoMock.ts";
import { usePlaybackTimeline } from "../src/state/playback-timeline.ts";
import { useTorrentMetrics } from "../src/state/torrent-metrics.ts";

const createClient = () =>
  new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } });

test("progress bursts preserve query entities and unrelated subscribers", () => {
  const client = createClient();
  const status = { current: { id: "music-1" }, progressMs: 0, musicVolume: 20 };
  client.setQueryData(["/playback/status"], status);
  client.setQueryData(["/videos/player"], { currentVideo: { id: "video-1" }, position: 0 });

  const observer = new QueryObserver(client, { queryKey: ["/playback/status"], enabled: false });
  let notifications = 0;
  const dispose = observer.subscribe(() => notifications++);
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

  assert.equal(notifications, before);
  assert.equal(client.getQueryData(["/playback/status"]), cached);
  assert.equal(usePlaybackTimeline.getState().music.position, 500);
  assert.equal(usePlaybackTimeline.getState().video.position, 500);
  dispose();
  client.clear();
});

test("duplicate ticks retain references and malformed messages are ignored", () => {
  const client = createClient();
  usePlaybackTimeline.getState().musicTick("same", 10);

  const before = usePlaybackTimeline.getState();
  usePlaybackTimeline.getState().musicTick("same", 10);
  assert.equal(usePlaybackTimeline.getState(), before);

  for (const raw of [
    "invalid",
    "null",
    "[]",
    "{}",
    '{"type":1}',
    JSON.stringify({ type: "playback.progress", payload: null }),
    JSON.stringify({ type: "video:progress", payload: { videoId: "x", position: "bad" } }),
  ])
    assert.doesNotThrow(() => applyPlaybackMessage(client, raw));
  assert.equal(usePlaybackTimeline.getState(), before);
  client.clear();
});

test("queue events invalidate all history pages without touching libraries", () => {
  const client = createClient();

  for (const key of [
    queryKeys.resource("/history?page=1&limit=20"),
    queryKeys.resource("/history?page=2&limit=20"),
    ["/sounds"],
    ["/playback/queue"],
  ])
    client.setQueryData(key, []);
  applyPlaybackMessage(client, JSON.stringify({ type: "playback.queue.updated", payload: [] }));
  assert.equal(
    client.getQueryState(queryKeys.resource("/history?page=1&limit=20")).isInvalidated,
    true,
  );
  assert.equal(
    client.getQueryState(queryKeys.resource("/history?page=2&limit=20")).isInvalidated,
    true,
  );
  assert.equal(client.getQueryState(["/sounds"]).isInvalidated, false);
  assert.deepEqual(affectedResources("/sounds/1"), ["/sounds"]);
  client.clear();
});

test("one WebSocket per client, controlled reconnect, active-only resync and cleanup", async (t) => {
  const originalSocket = globalThis.WebSocket;
  const originalLocation = globalThis.location;
  const sockets = [];
  class FakeSocket {
    onopen = null;
    onclose = null;
    onmessage = null;
    onerror = null;
    closed = false;
    constructor() {
      sockets.push(this);
    }
    close() {
      this.closed = true;
    }
  }
  globalThis.WebSocket = FakeSocket;
  globalThis.location = { protocol: "https:", host: "test.local" };
  t.mock.timers.enable({ apis: ["setTimeout"] });

  const client = createClient();
  client.setQueryData(["active"], 1);
  client.setQueryData(["inactive"], 1);

  const observer = new QueryObserver(client, {
    queryKey: ["active"],
    staleTime: Infinity,
    queryFn: () => 2,
  });
  const unsubscribe = observer.subscribe(() => {});
  const first = connectRealtime(client);
  const second = connectRealtime(client);
  t.mock.timers.tick(1);
  assert.equal(sockets.length, 1);
  sockets[0].onopen();
  first();
  assert.equal(sockets[0].closed, false);
  sockets[0].onclose();
  t.mock.timers.tick(999);
  assert.equal(sockets.length, 1);
  t.mock.timers.tick(1);
  assert.equal(sockets.length, 2);
  sockets[1].onopen();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(client.getQueryState(["inactive"]).isInvalidated, false);
  assert.equal(client.getQueryData(["active"]), 2);
  second();
  assert.equal(sockets[1].closed, true);
  assert.equal(sockets[1].onmessage, null);
  t.mock.timers.tick(60000);
  assert.equal(sockets.length, 2);
  unsubscribe();
  client.clear();
  t.mock.timers.reset();
  globalThis.WebSocket = originalSocket;
  if (originalLocation === undefined) delete globalThis.location;
  else globalThis.location = originalLocation;
});

test("development mocks support authentication and all resource mutations", () => {
  assert.equal(mayMockRequest("/auth/login", "POST"), true);
  assert.equal(mayMockRequest("/auth/logout", "POST"), true);
  assert.equal(mayMockRequest("/settings", "GET"), true);
  assert.equal(mayMockRequest("/music/queue", "POST"), true);
  assert.equal(mayMockRequest("/auto-channel/settings", "PATCH"), true);
});

test("failed writes are never replayed and abort signals reach fetch", async () => {
  const original = globalThis.fetch;
  let requests = 0;
  try {
    globalThis.fetch = async () => {
      requests++;
      throw new Error("offline");
    };

    await assert.rejects(api("/music/queue", "POST", { url: "example" }), /offline/);
    assert.equal(requests, 1);

    const controller = new AbortController();
    let signal;
    globalThis.fetch = async (_url, options) => {
      signal = options.signal;
      throw new DOMException("cancelled", "AbortError");
    };

    controller.abort();
    await assert.rejects(api("/videos", "GET", undefined, { signal: controller.signal }), {
      name: "AbortError",
    });
    assert.equal(signal, controller.signal);
  } finally {
    globalThis.fetch = original;
  }
});

test("paginated requests retain content while the next page is loading", async () => {
  const { resourceOptions } = await import("../src/lib/query-options.ts");
  const client = createClient();
  const original = globalThis.fetch;
  const first = { data: [{ id: 1 }], meta: { page: 1 } };
  client.setQueryData(queryKeys.resource("/history?page=1&limit=20"), first);

  const observer = new QueryObserver(client, resourceOptions("/history?page=1&limit=20"));
  const unsubscribe = observer.subscribe(() => {});
  let finish;
  globalThis.fetch = () =>
    new Promise((resolve) => {
      finish = resolve;
    });
  try {
    observer.setOptions(resourceOptions("/history?page=2&limit=20"));
    assert.equal(observer.getCurrentResult().data, first);
    assert.equal(observer.getCurrentResult().isPlaceholderData, true);
    assert.equal(observer.getCurrentResult().isPending, false);

    const next = { data: [{ id: 2 }], meta: { page: 2 } };
    finish(new Response(JSON.stringify(next), { headers: { "content-type": "application/json" } }));
    await observer.refetch();
    assert.deepEqual(observer.getCurrentResult().data, next);
    assert.equal(observer.getCurrentResult().isPlaceholderData, false);
  } finally {
    globalThis.fetch = original;
    unsubscribe();
    client.clear();
  }
});

test("canonical query keys preserve filters and distinguish pages", () => {
  assert.deepEqual(
    queryKeys.resource("/history?page=1&limit=20"),
    queryKeys.resource("/history?limit=20&page=1"),
  );
  assert.notDeepEqual(
    queryKeys.videoSearch("trailer", "local", 1),
    queryKeys.videoSearch("trailer", "youtube", 1),
  );
  assert.notDeepEqual(queryKeys.videoLibrary(1), queryKeys.videoLibrary(2));
});

test("upload cancellation removes listeners and does not replay the request", async () => {
  const { getEventListeners } = await import("node:events");
  const { uploadVideo } = await import("../src/lib/video-api.ts");
  const original = globalThis.XMLHttpRequest;
  const requests = [];
  class UploadRequest {
    upload = {};
    onabort = null;
    onerror = null;
    constructor() {
      requests.push(this);
    }
    open() {}
    send() {}
    abort() {
      this.onabort();
    }
  }
  globalThis.XMLHttpRequest = UploadRequest;

  const controller = new AbortController();
  try {
    const request = uploadVideo({
      file: new File(["fixture"], "sample.mp4"),
      title: "Sample",
      description: "",
      signal: controller.signal,
      onProgress: () => {},
    });
    assert.equal(getEventListeners(controller.signal, "abort").length, 1);
    controller.abort();
    await assert.rejects(request, { name: "AbortError" });
    assert.equal(getEventListeners(controller.signal, "abort").length, 0);
    assert.equal(requests.length, 1);
  } finally {
    globalThis.XMLHttpRequest = original;
  }
});

test("StrictMode setup cleanup setup leaves one live WebSocket", (t) => {
  const originalSocket = globalThis.WebSocket;
  const originalLocation = globalThis.location;
  const sockets = [];
  class FakeSocket {
    constructor() {
      sockets.push(this);
    }
    close() {}
  }
  globalThis.WebSocket = FakeSocket;
  globalThis.location = { protocol: "http:", host: "test.local" };
  t.mock.timers.enable({ apis: ["setTimeout"] });

  const client = createClient();
  try {
    const discard = connectRealtime(client);
    discard();

    const release = connectRealtime(client);
    t.mock.timers.tick(1);
    assert.equal(sockets.length, 1);
    release();
    t.mock.timers.tick(60000);
    assert.equal(sockets.length, 1);
  } finally {
    client.clear();
    t.mock.timers.reset();
    globalThis.WebSocket = originalSocket;
    if (originalLocation === undefined) delete globalThis.location;
    else globalThis.location = originalLocation;
  }
});

test("video lifecycle refreshes every unified history page, but progress does not", () => {
  const client = createClient();
  const keys = [
    queryKeys.resource("/history?page=1&limit=20"),
    queryKeys.resource("/history?page=2&limit=20&kind=video"),
  ];

  for (const key of [...keys, ["/sounds"]]) client.setQueryData(key, []);
  applyPlaybackMessage(
    client,
    JSON.stringify({ type: "video:progress", payload: { videoId: "video", position: 10 } }),
  );

  for (const key of keys) assert.equal(client.getQueryState(key).isInvalidated, false);
  applyPlaybackMessage(client, JSON.stringify({ type: "video:ended", payload: { id: "video" } }));

  for (const key of keys) assert.equal(client.getQueryState(key).isInvalidated, true);
  assert.equal(client.getQueryState(["/sounds"]).isInvalidated, false);
  client.clear();
});

test("torrent metric bursts stay isolated in Zustand and clear on stop", () => {
  const client = createClient();
  const status = { state: "playing", currentVideo: { id: "tor-1", provider: "torrent" } };
  client.setQueryData(["/videos/player"], status);
  client.setQueryData(["/videos/queue"], { data: [], meta: { total: 0 } });

  const observer = new QueryObserver(client, { queryKey: ["/videos/player"], enabled: false });
  let notifications = 0;
  const dispose = observer.subscribe(() => notifications++);
  const before = notifications;

  for (let i = 1; i <= 200; i++)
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

  assert.equal(notifications, before);
  assert.equal(client.getQueryData(["/videos/player"]), status);
  assert.equal(client.getQueryState(["/videos/queue"]).isInvalidated, false);
  assert.equal(useTorrentMetrics.getState().videoId, "tor-1");
  assert.equal(useTorrentMetrics.getState().metrics?.peers, 5);

  applyPlaybackMessage(client, JSON.stringify({ type: "video:stopped", payload: {} }));
  assert.equal(useTorrentMetrics.getState().videoId, null);
  assert.equal(useTorrentMetrics.getState().metrics, null);
  dispose();
  client.clear();
});

test("video mock supports paginated torrent resolution and queueing without touching local library", () => {
  const mock = createVideoMock();
  const beforeLibrary = mock.handle("/videos", "GET").meta.total;
  const resolved = mock.handle("/videos/torrent/resolve?page=1&limit=1", "POST", {
    magnet: `magnet:?xt=urn:btih:${"c".repeat(40)}`,
  });
  assert.equal(resolved.files.data.length, 1);
  assert.equal(resolved.files.meta.total, 2);
  assert.equal(resolved.files.meta.hasNextPage, true);

  const page2 = mock.handle(
    `/videos/torrent/resolutions/${resolved.resolutionId}/files?page=2&limit=1`,
    "GET",
  );
  assert.equal(page2.data.length, 1);
  assert.equal(page2.data[0].index, 1);

  const queued = mock.handle("/videos/queue", "POST", {
    provider: "torrent",
    resolutionId: resolved.resolutionId,
    fileIndex: 1,
    title: "Mock Torrent",
  });
  assert.equal(queued.video.provider, "torrent");
  assert.equal(queued.video.title, "Mock Torrent");
  assert.equal(mock.handle("/videos", "GET").meta.total, beforeLibrary);
});

test("frontend magnet validation accepts conventional magnet links with optional/unknown params and rejects invalid ones", () => {
  const bbb =
    "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F&xs=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2Fbig-buck-bunny.torrent";
  const parsed = parseMagnetLink(bbb);
  assert.equal(parsed?.infoHash, "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c");
  assert.equal(parsed?.name, "Big Buck Bunny");
  assert.equal(isValidMagnetLink(`${bbb}&unknown_param=1&x.pe=8.8.8.8:6881`), true);
  assert.equal(isValidMagnetLink("magnet:?xt=urn:btih:3WBFL3G4PSRV7MF3QEJSHW6QMW5B63I4"), true);

  const malformedTrackers =
    "magnet:?xt=urn:btih:d9d861b34ba077a28451c0bd7359b68ca19cec53&dn=Homem-AranhaUmNovoDia.2026.1080p.WEB-DL.x264.DUAL.5.1&xl=3784908073&tr=udptracker.openbittorrent.com80announce&tr=udptracker.opentrackr.org1337announce&tr=udptracker.btzoo.eu80announce";
  const parsedMalformed = parseMagnetLink(malformedTrackers);
  assert.equal(parsedMalformed?.infoHash, "d9d861b34ba077a28451c0bd7359b68ca19cec53");
  assert.equal(parsedMalformed?.name, "Homem-AranhaUmNovoDia.2026.1080p.WEB-DL.x264.DUAL.5.1");
  assert.equal(isValidMagnetLink(malformedTrackers), true);

  for (const invalid of [
    "",
    "https://example.org/video.mp4",
    "magnet:?dn=NoHash",
    "magnet:?xt=urn:btih:short",
    `magnet:?xt=urn:btih:${"a".repeat(40)}&xt=urn:btih:${"b".repeat(40)}`,
  ])
    assert.equal(isValidMagnetLink(invalid), false, invalid);
});

test("unified queue events refresh /queue without progress bursts invalidating it", () => {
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

  assert.equal(client.getQueryState(["/queue"]).isInvalidated, false);

  applyPlaybackMessage(client, JSON.stringify({ type: "queue.updated", payload: {} }));
  assert.equal(client.getQueryState(["/queue"]).isInvalidated, true);
  assert.equal(client.getQueryState(["/sounds"]).isInvalidated, false);
  assert.equal(client.getQueryState(["/videos", 1]).isInvalidated, false);
});

test("settings.updated invalidates only /settings without touching unrelated queries", () => {
  const client = new QueryClient();
  client.setQueryData(["/settings"], { botName: "Old", torrentEnabled: false });
  client.setQueryData(["/sounds"], [{ id: 1 }]);
  client.setQueryData(["/queue"], []);

  applyPlaybackMessage(
    client,
    JSON.stringify({ type: "settings.updated", payload: { botName: "New", torrentEnabled: true } }),
  );
  assert.equal(client.getQueryState(["/settings"]).isInvalidated, true);
  assert.equal(client.getQueryState(["/sounds"]).isInvalidated, false);
  assert.equal(client.getQueryState(["/queue"]).isInvalidated, false);
});

test("DEBUG=TRUE enables development mocks", () => {
  assert.equal(isDebugMode("TRUE", true), true);
});
test("DEBUG=true enables development mocks", () => {
  assert.equal(isDebugMode("true", true), true);
});
test("DEBUG cannot enable mocks in production", () => {
  assert.equal(isDebugMode("TRUE", false), false);
  assert.equal(isDebugMode("false", true), false);
  assert.equal(isDebugMode(undefined, true), false);
});
