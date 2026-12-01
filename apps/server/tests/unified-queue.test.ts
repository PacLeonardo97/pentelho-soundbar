import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import type { VideoPlaybackStatus } from "@soundbot/shared";
import Database from "better-sqlite3";

const isolatedDataDir = mkdtempSync(join(tmpdir(), "soundbot-unified-queue-"));
process.env.DATA_PATH = isolatedDataDir;

const { MediaQueueRepository } = await import("../src/modules/queue/media-queue-repository.js");
const { SettingsRepository } =
  await import("../src/modules/settings/repositories/settings-repository.js");
const { VideoCollectionsRepository } =
  await import("../src/modules/video/repositories/video-collections-repository.js");
const { publicVideo, VideoRepository } =
  await import("../src/modules/video/repositories/video-repository.js");
const { VideoPlaybackService } =
  await import("../src/modules/video/services/video-playback-service.js");
const { PaginationHandler } = await import("../src/shared/pagination-handler.js");

function migratedDb() {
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
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migrations in an isolated in-memory test DB.
    db.exec(readFileSync(new URL(`../migrations/${name}`, import.meta.url), "utf8"));
  }

  return db;
}

void test("migration 008 unifica video_queue em media_queue e remove a tabela antiga", () => {
  const db = new Database(":memory:");
  try {
    for (const name of [
      "001_initial.sql",
      "002_music.sql",
      "003_music_history_requests.sql",
      "004_video_library.sql",
      "005_video_collections.sql",
      "006_history.sql",
      "007_torrent_sources.sql",
    ]) {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migrations in an isolated in-memory test DB.
      db.exec(readFileSync(new URL(`../migrations/${name}`, import.meta.url), "utf8"));
    }

    const legacyId = randomUUID();
    db.prepare("INSERT INTO video_queue(id,video_json,position,request_json) VALUES (?,?,?,?)").run(
      legacyId,
      JSON.stringify({
        id: randomUUID(),
        provider: "local",
        title: "Migrated Clip",
        description: "",
        thumbnailUrl: "",
        duration: 42,
        width: 1280,
        height: 720,
        fps: 30,
        sizeBytes: 1234,
        createdAt: new Date().toISOString(),
      }),
      0,
      JSON.stringify({ requestedBy: "admin", source: "web" }),
    );

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration in an isolated in-memory test DB.
    db.exec(readFileSync(new URL("../migrations/008_unified_queue.sql", import.meta.url), "utf8"));

    const oldTable = db
      .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name='video_queue'")
      .get();
    assert.equal(oldTable, undefined);

    const queue = new MediaQueueRepository(db);
    const listed = queue.list(new PaginationHandler({}));
    assert.equal(listed.meta.total, 1);
    assert.equal(listed.data[0]?.id, legacyId);
    assert.equal(listed.data[0]?.kind, "video");
    assert.equal(listed.data[0]?.title, "Migrated Clip");
  } finally {
    db.close();
  }
});

void test("fila unificada armazena som, música e vídeo na mesma tabela, permite reordenar e paginar", () => {
  const db = migratedDb();
  try {
    const soundId = Number(
      db
        .prepare(
          "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('Buzina','b.wav','b.wav','b.wav','audio/wav',100,1500)",
        )
        .run().lastInsertRowid,
    );
    const musicId = Number(
      db
        .prepare(
          "INSERT INTO music_tracks(provider,provider_id,title,artist,url,playable,duration_ms) VALUES ('youtube','trk1','Rock Anthem','Band','https://youtube.com/watch?v=1',1,180000)",
        )
        .run().lastInsertRowid,
    );

    const queue = new MediaQueueRepository(db);
    const vId = randomUUID();
    const sId = randomUUID();
    const mId = randomUUID();

    queue.add({
      id: vId,
      kind: "video",
      payload: {
        id: randomUUID(),
        provider: "local",
        title: "Filme 1",
        description: "",
        thumbnailUrl: "",
        duration: 120,
        width: 1280,
        height: 720,
        fps: 30,
        sizeBytes: 2048,
        createdAt: new Date().toISOString(),
      },
      request: { requestedBy: "admin", source: "web" },
    });
    queue.add({
      id: sId,
      kind: "sound",
      payload: { soundId },
      request: { requestedBy: "admin", source: "web" },
    });
    queue.add({
      id: mId,
      kind: "music",
      payload: { musicId },
      request: { requestedBy: "admin", source: "web" },
    });

    const page = queue.list(new PaginationHandler({ page: "1", limit: "2" }));
    assert.equal(page.meta.total, 3);
    assert.equal(page.meta.totalPages, 2);
    assert.equal(page.meta.hasNextPage, true);
    assert.deepEqual(
      page.data.map((entry) => [entry.kind, entry.title]),
      [
        ["video", "Filme 1"],
        ["sound", "Buzina"],
      ],
    );

    queue.reorder([mId, vId, sId]);
    assert.deepEqual(
      queue.listAll().map((entry) => entry.id),
      [mId, vId, sId],
    );
  } finally {
    db.close();
  }
});

void test("transição cruzada: vídeo tocando enfileira som e inicia som ao terminar; som tocando enfileira vídeo e inicia vídeo ao terminar", async () => {
  const db = migratedDb();
  try {
    const soundId = Number(
      db
        .prepare(
          "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('Vinheta','v.wav','v.wav','v.wav','audio/wav',100,1000)",
        )
        .run().lastInsertRowid,
    );
    const catalog = new VideoRepository(db);
    const video1 = catalog.add({
      id: randomUUID(),
      title: "Video A",
      description: "",
      stored_filename: "a.mp4",
      mime_type: "video/mp4",
      duration: 60,
      width: 1280,
      height: 720,
      fps: 30,
      size_bytes: 1000,
    });
    const video2 = catalog.add({
      id: randomUUID(),
      title: "Video B",
      description: "",
      stored_filename: "b.mp4",
      mime_type: "video/mp4",
      duration: 90,
      width: 1280,
      height: 720,
      fps: 30,
      size_bytes: 2000,
    });

    const mediaQueue = new MediaQueueRepository(db);
    const collections = new VideoCollectionsRepository(db, mediaQueue);
    const settings = new SettingsRepository(db);
    const status: VideoPlaybackStatus = {
      state: "IDLE",
      currentVideo: null,
      position: 0,
      duration: null,
      volume: 50,
      viewers: 0,
      resolution: "1280x720",
      fps: 30,
      bitrateKbps: 2000,
      seekable: false,
      available: true,
    };

    let audioActive = false;
    const playedAudio: string[] = [];
    const stream = {
      status,
      get canPlay() {
        return !audioActive;
      },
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
    const player = new VideoPlaybackService(
      stream,
      catalog,
      collections,
      { search: async () => [] },
      settings,
      () => {},
    );
    player.isAudioActive = () => audioActive;
    player.onAudioNext = () => {
      const next = mediaQueue.takeIf((entry) => entry.kind !== "video");
      if (next) {
        audioActive = true;
        playedAudio.push(next.id);
      }
    };

    // 1) Video A starts playing; a Soundboard sound enters the unified queue behind it.
    await player.play({ provider: "local", videoId: video1.id });
    assert.equal(status.currentVideo?.title, "Video A");

    const queuedSoundId = randomUUID();
    mediaQueue.add({
      id: queuedSoundId,
      kind: "sound",
      payload: { soundId },
      request: { requestedBy: "web", source: "web" },
    });
    assert.equal(mediaQueue.count(), 1);
    assert.equal(playedAudio.length, 0);

    // 2) Video A ends -> automatically hands off to the queued sound!
    player.handleEvent("video:ended", {});
    await stream.stop();
    await player.ended();
    assert.equal(status.currentVideo, null);
    assert.deepEqual(playedAudio, [queuedSoundId]);
    assert.equal(audioActive, true);
    assert.equal(mediaQueue.count(), 0);

    // 3) While audio is playing, Video B is requested via play() -> enters unified queue without 409!
    await player.play({ provider: "local", videoId: video2.id });
    assert.equal(status.currentVideo, null);
    assert.equal(mediaQueue.count(), 1);
    assert.equal(mediaQueue.peek()?.kind, "video");

    // 4) Audio finishes -> hands off to Video B!
    audioActive = false;
    await player.next();
    assert.equal(status.currentVideo?.title, "Video B");
    assert.equal(mediaQueue.count(), 0);
  } finally {
    db.close();
  }
});

void test("Playback aceita som na fila durante vídeo (mediaLock=true) e entrega vídeo no topo ao onVideoNext", async () => {
  const { Playback, db, ts } = await import("../src/core.js");
  const originalConnected = ts.status.connected;
  const localPlayback = new Playback();
  const previousQueue = localPlayback.mediaQueue.entries();
  try {
    ts.status.connected = true;
    localPlayback.clearQueue();
    localPlayback.mediaLock = true;

    const soundId = Number(
      db
        .prepare(
          "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('BeepQueueTest','beep.wav','beep.wav','beep.wav','audio/wav',64,500)",
        )
        .run().lastInsertRowid,
    );

    const soundQueueId = randomUUID();
    localPlayback.enqueue({
      id: soundQueueId,
      soundId,
      requestedBy: "web",
      source: "web",
    });

    assert.equal(localPlayback.mediaQueue.count(), 1);
    assert.equal(localPlayback.mediaQueue.peek()?.id, soundQueueId);
    assert.equal(localPlayback.current, null);

    // Put a video at the front of the unified queue, release mediaLock, and trigger hand-off.
    const videoQueueId = randomUUID();
    localPlayback.mediaQueue.add(
      {
        id: videoQueueId,
        kind: "video",
        payload: {
          id: randomUUID(),
          provider: "local",
          title: "Next Video",
          description: "",
          thumbnailUrl: "",
          duration: 30,
          width: 1280,
          height: 720,
          fps: 30,
          sizeBytes: 1024,
          createdAt: new Date().toISOString(),
        },
        request: { requestedBy: "web", source: "web" },
      },
      true,
    );

    let handedOffToVideo = 0;
    localPlayback.onVideoNext = () => {
      handedOffToVideo++;
    };

    localPlayback.mediaLock = false;
    localPlayback.advanceFromQueue();
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.equal(handedOffToVideo, 1);
    assert.equal(localPlayback.mediaQueue.peek()?.id, videoQueueId);
  } finally {
    localPlayback.mediaLock = false;
    localPlayback.mediaQueue.replaceAll(previousQueue);
    ts.status.connected = originalConnected;
    rmSync(isolatedDataDir, { recursive: true, force: true });
  }
});
