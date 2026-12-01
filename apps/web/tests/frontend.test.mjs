import assert from "node:assert/strict";
import { test } from "node:test";

import { QueryClient, QueryObserver } from "@tanstack/react-query";

import { api } from "../src/lib/api.ts";
import { mayMockRequest } from "../src/lib/api-policy.ts";
import { applyPlaybackMessage } from "../src/lib/playback-events.ts";
import { affectedResources, queryKeys } from "../src/lib/query-keys.ts";
import { connectRealtime } from "../src/lib/realtime.ts";
import { usePlaybackTimeline } from "../src/state/playback-timeline.ts";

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

test("mock fallback allows authentication writes but not other mutations", () => {
  assert.equal(mayMockRequest("/auth/login", "POST"), true);
  assert.equal(mayMockRequest("/auth/logout", "POST"), true);
  assert.equal(mayMockRequest("/settings", "GET"), true);
  assert.equal(mayMockRequest("/music/queue", "POST"), false);
  assert.equal(mayMockRequest("/auto-channel/settings", "PATCH"), false);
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
