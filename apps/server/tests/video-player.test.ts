import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import type { VideoPlaybackStatus } from "@soundbot/shared";
import Database from "better-sqlite3";

import { HistoryRepository } from "../src/modules/history/history-repository.js";
import { HistoryService } from "../src/modules/history/history-service.js";
import { SettingsRepository } from "../src/modules/settings/repositories/settings-repository.js";
import { VideoCollectionsRepository } from "../src/modules/video/repositories/video-collections-repository.js";
import {
  publicVideo,
  VideoRepository,
} from "../src/modules/video/repositories/video-repository.js";
import { VideoPlaybackService } from "../src/modules/video/services/video-playback-service.js";
import { PaginationHandler } from "../src/shared/pagination-handler.js";

function database() {
  const db = new Database(":memory:");

  for (const name of [
    "001_initial.sql",
    "002_music.sql",
    "003_music_history_requests.sql",
    "004_video_library.sql",
    "005_video_collections.sql",
    "006_history.sql",
    "007_torrent_sources.sql",
    "008_unified_queue.sql",
  ]) {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration names in an isolated in-memory test database.
    db.exec(readFileSync(new URL(`../migrations/${name}`, import.meta.url), "utf8"));
  }

  return db;
}

function fixture() {
  const db = database();
  const catalog = new VideoRepository(db);
  const collections = new VideoCollectionsRepository(db);
  const settings = new SettingsRepository(db);
  const videos = ["First", "Second", "Third"].map((title) =>
    catalog.add({
      id: randomUUID(),
      title,
      description: "Original description",
      stored_filename: `${title}.mp4`,
      mime_type: "video/mp4",
      duration: 60,
      width: 1280,
      height: 720,
      fps: 30,
      size_bytes: 1000,
    }),
  );
  const events: string[] = [];
  const status: VideoPlaybackStatus = {
    state: "IDLE",
    currentVideo: null,
    position: 0,
    duration: null,
    volume: 20,
    viewers: 0,
    resolution: "1280x720",
    fps: 30,
    bitrateKbps: 2000,
    seekable: false,
    available: true,
  };
  const stream = {
    status,
    canPlay: true,
    play: async (id: string) => {
      status.currentVideo = publicVideo(catalog.get(id)!);
      status.state = "PLAYING";

      return status;
    },
    stop: async () => {
      player.handleEvent("video:stopped", {});
      status.currentVideo = null;
      status.state = "IDLE";

      return status;
    },
    pause: () => status,
    resume: () => status,
    seek: async () => status,
    volume: async () => status,
    syncVolume: () => {},
  };
  const youtube = { search: async () => [] };
  const player = new VideoPlaybackService(stream, catalog, collections, youtube, settings, (type) =>
    events.push(type),
  );

  return { db, catalog, collections, settings, player, stream, videos, events };
}

void test("video queue advances, preserves requesters and records generic history", async () => {
  const f = fixture();
  try {
    await f.player.play({ provider: "local", videoId: f.videos[0]!.id });
    await f.player.enqueue(
      { provider: "local", videoId: f.videos[1]!.id },
      {
        requestedBy: "uid-maria",
        requestedName: "Maria",
        source: "teamspeak",
        commandName: "playvideo",
      },
    );
    await f.player.enqueue({ provider: "local", videoId: f.videos[2]!.id });
    f.player.handleEvent("video:ended", {});
    await f.stream.stop();
    await f.player.ended();
    assert.equal(f.player.status.currentVideo?.title, "Second");

    const history = new HistoryRepository(f.db).paginate(new PaginationHandler({}), "video");
    assert.equal(history.meta.total, 2);
    assert.equal(history.data.find((row) => row.title === "First")?.status, "completed");
    assert.equal(history.data.find((row) => row.title === "First")?.requested_name, "admin");
    assert.equal(history.data.find((row) => row.title === "Second")?.requested_name, "Maria");
    assert.equal(history.data.find((row) => row.title === "Second")?.requested_by, "uid-maria");
    assert.equal(history.data.find((row) => row.title === "Second")?.command_name, "playvideo");
    assert.equal(f.collections.entries().length, 1);
    await f.player.previous();
    assert.equal(f.player.status.currentVideo?.title, "First");
  } finally {
    f.db.close();
  }
});

void test("repeat persists, repeat one replays and invalid reorders preserve the queue", async () => {
  const f = fixture();
  try {
    await f.player.play({ provider: "local", videoId: f.videos[0]!.id });
    await f.player.enqueue({ provider: "local", videoId: f.videos[1]!.id });
    f.player.repeat("one");
    assert.equal(JSON.parse(f.settings.get("video_repeat")!), "one");
    f.player.handleEvent("video:ended", {});
    await f.stream.stop();
    await f.player.ended();
    assert.equal(f.player.status.currentVideo?.title, "First");

    const before = f.collections.entries().map((item) => item.id);
    assert.throws(() => f.player.reorder([randomUUID()]), { statusCode: 409 });
    assert.deepEqual(
      f.collections.entries().map((item) => item.id),
      before,
    );
    f.player.shuffle();
    assert.deepEqual(new Set(f.collections.entries().map((item) => item.id)), new Set(before));
    assert.equal(
      f.collections
        .history(new PaginationHandler({}))
        .data.some((item) => item.status === "completed"),
      true,
    );
  } finally {
    f.db.close();
  }
});

void test("disconnected queue persists, restores ownership and is not consumed by next", async () => {
  const f = fixture();
  try {
    f.stream.canPlay = false;
    await f.player.enqueue(
      { provider: "local", videoId: f.videos[0]!.id },
      { requestedBy: "uid", requestedName: "Leo", source: "teamspeak" },
    );

    const restored = new VideoCollectionsRepository(f.db);
    assert.equal(restored.entries()[0]?.request.requestedName, "Leo");
    await assert.rejects(f.player.next(), { statusCode: 409 });
    assert.equal(restored.entries().length, 1);
    f.stream.canPlay = true;
    await f.player.next();
    assert.equal(f.player.status.currentVideo?.title, "First");
  } finally {
    f.db.close();
  }
});

void test("history accepts unrelated domains, filters in SQLite and keeps snapshots after removal", () => {
  const db = database();
  try {
    const repository = new HistoryRepository(db);
    const events: string[] = [];
    const service = new HistoryService(repository, (type) => events.push(type));
    const id = service.record({
      category: "maintenance",
      title: "Backup",
      requestedBy: "scheduler",
      source: "event",
      status: "running",
      metadata: { destination: "private storage" },
    });
    service.update(id, "completed");
    assert.equal(
      repository.paginate(new PaginationHandler({}), "maintenance").data[0]?.status,
      "completed",
    );
    assert.equal(events.length, 2);
    db.prepare(
      "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('Preserved','a.wav','a.wav','a.wav','audio/wav',1,1000)",
    ).run();
    db.prepare(
      "INSERT INTO playback_history(sound_id,requested_by,requested_name,source,status) VALUES (1,'uid','Maria','teamspeak','completed')",
    ).run();
    db.prepare("UPDATE sounds SET name='Renamed' WHERE id=1").run();

    const sound = repository.paginate(new PaginationHandler({}), "sound");
    assert.equal(sound.meta.total, 1);
    assert.equal(sound.data[0]?.title, "Preserved");
    assert.equal(sound.data[0]?.requested_name, "Maria");
    assert.equal(repository.paginate(new PaginationHandler({ page: "99" }), "sound").meta.total, 1);
  } finally {
    db.close();
  }
});

void test("sound history starts when requested and preserves its timestamp and channel", async () => {
  const { recordSoundQueued, markSoundPlaying, finishSound } =
    await import("../src/modules/history/sound-history-adapter.js");
  const db = database();
  try {
    db.prepare(
      "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('Sound','s.wav','s.wav','s.wav','audio/wav',1,1000)",
    ).run();

    const request = {
      id: "queue-sound",
      soundId: 1,
      requestedBy: "uid",
      requestedName: "Maria",
      source: "teamspeak",
    };
    recordSoundQueued(db, request);
    recordSoundQueued(db, request);

    const history = new HistoryRepository(db);
    const before = history.list(20, 0)[0]!;
    assert.equal(before.status, "queued");
    assert.equal(history.list(20, 0).length, 1);
    markSoundPlaying(db, request.id, "channel-2");
    finishSound(db, request.id, "completed");

    const after = history.list(20, 0)[0]!;
    assert.equal(after.played_at, before.played_at);
    assert.equal(after.status, "completed");
    assert.equal(after.metadata.channel_id, "channel-2");
    assert.equal(after.requested_name, "Maria");
  } finally {
    db.close();
  }
});

void test("an unavailable queued provider records failure and advances to the next video", async () => {
  const f = fixture();
  try {
    f.collections.add(
      { ...publicVideo(f.videos[0]!), id: randomUUID(), provider: "torrent" },
      { requestedBy: "admin", source: "web" },
    );
    f.collections.add(publicVideo(f.videos[1]!), { requestedBy: "admin", source: "web" });
    await f.player.next();
    assert.equal(f.player.status.currentVideo?.title, "Second");
    assert.equal(f.collections.entries().length, 0);
    assert.equal(
      new HistoryRepository(f.db).list(20, 0).some((row) => row.status === "error"),
      true,
    );
  } finally {
    f.db.close();
  }
});
