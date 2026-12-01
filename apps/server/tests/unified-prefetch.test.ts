import assert from "node:assert/strict";
import { test } from "node:test";

import type { VideoItem } from "@soundbot/shared";
import Database from "better-sqlite3";

import type { AudioPipeline } from "../src/modules/audio/audio-pipeline.js";
import {
  MediaPrefetchService,
  type PrefetchedVideoResult,
} from "../src/modules/queue/media-prefetch-service.js";
import { MediaQueueRepository } from "../src/modules/queue/media-queue-repository.js";

function createQueueDb() {
  const db = new Database(":memory:");
  db.exec(`
    CREATE TABLE media_queue (
      id TEXT PRIMARY KEY,
      kind TEXT NOT NULL CHECK(kind IN ('sound','music','video')),
      position INTEGER NOT NULL,
      payload_json TEXT NOT NULL,
      request_json TEXT NOT NULL,
      created_at TEXT DEFAULT CURRENT_TIMESTAMP
    );
  `);

  return { db, queue: new MediaQueueRepository(db) };
}

function fakeVideo(overrides: Partial<VideoItem> = {}): VideoItem {
  return {
    id: "00000000-0000-4000-8000-000000000001",
    provider: "torrent",
    title: "Filme em Torrent",
    description: "",
    thumbnailUrl: null,
    duration: 120,
    width: 1280,
    height: 720,
    fps: 30,
    sizeBytes: 1024,
    createdAt: new Date().toISOString(),
    ...overrides,
  };
}

function fakePipeline(bufferedBytes = 4096) {
  let closed = false;

  return {
    pipeline: {
      bufferedBytes,
      error: undefined,
      close() {
        closed = true;
      },
    } as unknown as AudioPipeline,
    get closed() {
      return closed;
    },
  };
}

void test("unified prefetch preloads video/torrent while music is playing and promotes on consumption", async () => {
  const { db, queue } = createQueueDb();
  try {
    const events: Array<{ type: string; payload: unknown }> = [];
    let audioPlaying = true;
    let videoPlaying = false;
    let prefetchCalls = 0;
    let promoted = 0;
    let disposed = 0;

    const video = fakeVideo();
    queue.add({
      id: "queue-video-1",
      kind: "video",
      payload: video,
      request: { requestedBy: "admin", source: "web" },
    });

    const prefetch = new MediaPrefetchService(
      queue,
      () => audioPlaying,
      () => false,
      () => fakePipeline().pipeline,
      (type, payload) => events.push({ type, payload }),
    );
    prefetch.attachVideo({
      isActive: () => videoPlaying,
      prefetch: async (item): Promise<PrefetchedVideoResult> => {
        prefetchCalls++;

        return {
          video: item,
          source: {
            path: "http://127.0.0.1:9999/stream",
            remote: true,
            internal: true,
            hasAudio: true,
          },
          promote: async () => {
            promoted++;

            return {
              video: item,
              source: {
                path: "http://127.0.0.1:9999/stream",
                remote: true,
                internal: true,
                hasAudio: true,
              },
            };
          },
          dispose: () => {
            disposed++;
          },
        };
      },
    });

    prefetch.sync();
    assert.equal(prefetchCalls, 1);
    assert.deepEqual(prefetch.state, { itemId: "queue-video-1", kind: "video" });
    assert.equal(events[0]?.type, "playback.prebuffer.started");

    // Music ends and video takes over via claimed handle.
    audioPlaying = false;
    videoPlaying = true;

    const claimed = prefetch.claimVideo("queue-video-1");
    assert.ok(claimed);
    // Syncing after removing from queue must NOT dispose the claimed prefetch.
    queue.take();
    prefetch.sync();
    assert.equal(disposed, 0);

    const consumed = await claimed.consume(new AbortController().signal);
    assert.ok(consumed);
    assert.equal(consumed.video.id, video.id);
    assert.equal(promoted, 1);
    assert.equal(disposed, 0);
    assert.equal(
      events.some((event) => event.type === "playback.prebuffer.used"),
      true,
    );
  } finally {
    db.close();
  }
});

void test("unified prefetch preloads music or sound while a video is playing and consumes on handoff", () => {
  const { db, queue } = createQueueDb();
  try {
    const events: Array<{ type: string; payload: unknown }> = [];
    const created: Array<{ id: string; kind: string; closed: () => boolean }> = [];
    let audioPlaying = false;
    let videoPlaying = true;

    queue.add({
      id: "queue-music-1",
      kind: "music",
      payload: { musicId: 42 },
      request: { requestedBy: "admin", source: "web" },
    });

    const prefetch = new MediaPrefetchService(
      queue,
      () => audioPlaying,
      () => false,
      (record) => {
        const fake = fakePipeline(8192);
        created.push({ id: record.id, kind: record.kind, closed: () => fake.closed });

        return fake.pipeline;
      },
      (type, payload) => events.push({ type, payload }),
    );
    prefetch.attachVideo({
      isActive: () => videoPlaying,
      prefetch: async () => {
        throw new Error("should not prefetch video");
      },
    });

    prefetch.sync();
    assert.equal(created.length, 1);
    assert.equal(created[0]?.id, "queue-music-1");
    assert.deepEqual(prefetch.state, { itemId: "queue-music-1", kind: "music" });

    // Video finishes and hands off to audio.
    videoPlaying = false;
    audioPlaying = true;
    queue.take();

    const pipeline = prefetch.takeAudio("queue-music-1");
    assert.ok(pipeline);
    assert.equal(created[0]?.closed(), false);
    assert.equal(
      events.some(
        (event) =>
          event.type === "playback.prebuffer.used" &&
          (event.payload as { bufferedBytes?: number }).bufferedBytes === 8192,
      ),
      true,
    );
  } finally {
    db.close();
  }
});

void test("changing queue head or stopping cancels prefetched resources and starts prefetching the new head", async () => {
  const { db, queue } = createQueueDb();
  try {
    const abortedSignals: boolean[] = [];
    const disposedIds: string[] = [];
    const closedPipelines: string[] = [];
    let playing = true;

    const firstVideo = fakeVideo({ id: "00000000-0000-4000-8000-000000000010", title: "V1" });
    queue.add({
      id: "item-video",
      kind: "video",
      payload: firstVideo,
      request: { requestedBy: "admin", source: "web" },
    });
    queue.add({
      id: "item-sound",
      kind: "sound",
      payload: { soundId: 7 },
      request: { requestedBy: "admin", source: "web" },
    });

    const prefetch = new MediaPrefetchService(
      queue,
      () => playing,
      () => false,
      (record) => {
        const fake = fakePipeline(1024);

        return {
          ...fake.pipeline,
          close() {
            fake.pipeline.close();
            closedPipelines.push(record.id);
          },
        } as unknown as AudioPipeline;
      },
      () => {},
    );
    prefetch.attachVideo({
      isActive: () => false,
      prefetch: async (item, signal) => {
        signal.addEventListener("abort", () => abortedSignals.push(true), { once: true });

        return {
          video: item,
          source: { path: "/tmp/v1.mp4", remote: false, hasAudio: true },
          dispose: () => {
            disposedIds.push(item.id);
          },
        };
      },
    });

    prefetch.sync();
    await Promise.resolve();
    assert.deepEqual(prefetch.state, { itemId: "item-video", kind: "video" });

    // Reorder so sound becomes head -> video prefetch is aborted/disposed, sound prefetch starts.
    queue.reorder(["item-sound", "item-video"]);
    prefetch.sync();
    assert.equal(abortedSignals.length, 1);
    assert.deepEqual(disposedIds, [firstVideo.id]);
    assert.deepEqual(prefetch.state, { itemId: "item-sound", kind: "sound" });

    // Stopping playback clears and closes the prefetched sound pipeline.
    playing = false;
    prefetch.sync();
    assert.equal(prefetch.state, null);
    assert.deepEqual(closedPipelines, ["item-sound"]);
  } finally {
    db.close();
  }
});
