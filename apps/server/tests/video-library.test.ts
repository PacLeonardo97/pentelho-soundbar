import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createReadStream, mkdtempSync, readdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Readable } from "node:stream";
import { test } from "node:test";

import multipart from "@fastify/multipart";
import Database from "better-sqlite3";
import Fastify from "fastify";

const dir = mkdtempSync(join(tmpdir(), "soundbot-video-"));
process.env.DATA_PATH = dir;
process.env.VIDEO_ENABLED = "false";
process.env.VIDEO_LOCAL_ENABLED = "true";
process.env.VIDEO_MAX_UPLOAD_SIZE_MB = "1";

const { VideoLibraryService } =
  await import("../src/modules/video/services/video-library-service.js");
const { LocalVideoProvider } =
  await import("../src/modules/video/providers/local-video-provider.js");
const { VideoRepository } = await import("../src/modules/video/repositories/video-repository.js");
const { PaginationHandler } = await import("../src/shared/pagination-handler.js");
const file = join(dir, "original.mp4");
execFileSync("ffmpeg", [
  "-hide_banner",
  "-loglevel",
  "error",
  "-f",
  "lavfi",
  "-i",
  "testsrc=size=160x120:rate=10",
  "-f",
  "lavfi",
  "-i",
  "sine=frequency=440",
  "-t",
  "1",
  "-c:v",
  "mpeg4",
  "-c:a",
  "aac",
  file,
]);
void test("biblioteca local preserva MP4, gera thumbnail, pagina, edita e exclui", async () => {
  const db = new Database(":memory:");
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture created under a private mkdtemp directory or fixed migration URL.
  db.exec(readFileSync(new URL("../migrations/004_video_library.sql", import.meta.url), "utf8"));

  const repository = new VideoRepository(db);
  const events: string[] = [];
  const service = new VideoLibraryService(repository, new LocalVideoProvider(), (type) =>
    events.push(type),
  );
  await service.initialize();
  try {
    const result = await service.upload({
      filename: "Trailer.mp4",
      mimetype: "video/mp4",
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture created under a private mkdtemp directory or fixed migration URL.
      file: createReadStream(file),
    });
    assert.equal(result.provider, "local");
    assert.equal(result.width, 160);
    assert.equal(result.height, 120);
    assert.ok(result.duration > 0);
    assert.equal("stored_filename" in result, false);

    const stored = repository.get(result.id)!;
    assert.deepEqual(
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture created under a private mkdtemp directory or fixed migration URL.
      readFileSync(join(join(dir, "videos"), stored.stored_filename)),
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture created under a private mkdtemp directory or fixed migration URL.
      readFileSync(file),
    );

    const thumbnail = service.thumbnail(result.id);
    let bytes = 0;

    for await (const chunk of thumbnail) bytes += (chunk as Buffer).length;
    assert.ok(bytes > 0);
    assert.equal(repository.list(new PaginationHandler({}), "Trailer").meta.total, 1);
    assert.equal(service.update(result.id, { title: "Novo título" }).title, "Novo título");
    await service.delete(result.id);
    assert.equal(repository.list(new PaginationHandler({})).meta.total, 0);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture created under a private mkdtemp directory or fixed migration URL.
    assert.deepEqual(readdirSync(join(dir, "videos")), []);
    assert.equal(events.length, 3);
    await assert.rejects(
      service.upload({
        filename: "fake.mp4",
        mimetype: "video/mp4",
        file: Readable.from([Buffer.from("not a video")]),
      }),
    );
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture created under a private mkdtemp directory or fixed migration URL.
    assert.deepEqual(readdirSync(join(dir, "videos")), []);
  } finally {
    db.close();
  }
});

void test("upload HTTP funciona com transmissão desativada e biblioteca local ativa", async () => {
  const { registerVideoModule } = await import("../src/modules/video/index.js");
  const { db } = await import("../src/core.js");
  const app = Fastify();
  await app.register(multipart);

  const { YouTubeVideoProvider } =
    await import("../src/modules/video/providers/youtube-video-provider.js");
  const youtube = new YouTubeVideoProvider(async () => ({
    duration: 0,
    entries: [
      { id: "aqz-KE-bpKQ", title: "Bunny", duration: 60 },
      { id: "abcdefghijk", title: "Segundo", duration: 120 },
    ],
  }));
  const stream = await registerVideoModule(app, db, () => {}, youtube);
  try {
    const search = await app.inject("/api/videos/search?provider=youtube&q=bunny&page=2&limit=1");
    assert.equal(search.statusCode, 200, search.body);
    assert.deepEqual(
      search
        .json<{ data: { title: string }[]; meta: { total: number } }>()
        .data.map((video) => video.title),
      ["Segundo"],
    );
    assert.equal(search.json<{ meta: { total: number } }>().meta.total, 2);
    assert.equal(
      (await app.inject("/api/videos/search?provider=youtube&q=bunny&page=0")).statusCode,
      400,
    );

    const beyond = await app.inject("/api/videos/search?provider=youtube&q=bunny&page=3&limit=1");
    assert.deepEqual(beyond.json<{ data: unknown[] }>().data, []);

    const boundary = "soundbot-upload-regression";
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixture generated by FFmpeg under a fresh mkdtemp directory.
    const video = readFileSync(file);
    const payload = Buffer.concat([
      Buffer.from(
        `--${boundary}\r\nContent-Disposition: form-data; name="file"; filename="upload.mp4"\r\nContent-Type: video/mp4\r\n\r\n`,
      ),
      video,
      Buffer.from(`\r\n--${boundary}--\r\n`),
    ]);
    const response = await app.inject({
      method: "POST",
      url: "/api/videos/upload",
      headers: { "content-type": `multipart/form-data; boundary=${boundary}` },
      payload,
    });
    assert.equal(response.statusCode, 200, response.body);

    const result = response.json<{ id: string; title: string }>();
    assert.equal(result.title, "upload");

    const queued = await app.inject({
      method: "POST",
      url: "/api/videos/queue",
      payload: { provider: "local", videoId: result.id },
    });
    assert.equal(queued.statusCode, 200, queued.body);
    assert.equal(
      (await app.inject("/api/videos/queue")).json<{ meta: { total: number } }>().meta.total,
      1,
    );

    const queueId = queued.json<{ id: string }>().id;
    assert.equal(
      (
        await app.inject({
          method: "PATCH",
          url: "/api/videos/queue/reorder",
          payload: { ids: [queueId] },
        })
      ).statusCode,
      200,
    );
    assert.equal(
      (
        await app.inject({
          method: "POST",
          url: "/api/videos/player/repeat",
          payload: { repeat: "all" },
        })
      ).statusCode,
      200,
    );
    assert.equal((await app.inject("/api/videos/player")).json<{ repeat: string }>().repeat, "all");
    assert.equal(
      (await app.inject({ method: "POST", url: "/api/videos/player/next" })).statusCode,
      409,
    );
    assert.equal(
      (await app.inject({ method: "POST", url: "/api/videos/player/shuffle" })).statusCode,
      200,
    );
    assert.equal(
      (await app.inject({ method: "DELETE", url: `/api/videos/queue/${queueId}` })).statusCode,
      200,
    );

    const post = (action: string, payload: unknown) =>
      app.inject({ method: "POST", url: `/api/videos/player/${action}`, payload });
    assert.equal((await post("volume", { volume: 25 })).statusCode, 200);

    const { playback } = await import("../src/core.js");
    assert.equal(playback.musicVolume, 25);
    assert.equal((await app.inject("/api/videos/player")).json<{ volume: number }>().volume, 25);
    assert.equal((await post("volume", { volume: 0 })).statusCode, 200);

    for (const payload of [{ volume: -1 }, { volume: 101 }, { volume: "50" }, {}])
      assert.equal((await post("volume", payload)).statusCode, 400);
    assert.equal((await post("seek", { position: 0 })).statusCode, 409);
    stream.status.currentVideo = {
      id: result.id,
      provider: "local",
      title: result.title,
      description: "",
      thumbnailUrl: "",
      duration: 10,
      width: 160,
      height: 120,
      fps: 10,
      sizeBytes: 1,
      createdAt: "",
    };
    stream.status.duration = 10;
    stream.status.seekable = true;
    stream.status.state = "CONNECTING";
    assert.equal((await post("seek", { position: 3 })).statusCode, 200);
    assert.equal(stream.status.position, 3);
    stream.status.state = "PAUSED";
    assert.equal((await post("seek", { position: 5 })).statusCode, 200);
    assert.equal(stream.status.state, "PAUSED");

    for (const payload of [{ position: -1 }, { position: 11 }, { position: "3" }, {}])
      assert.equal((await post("seek", payload)).statusCode, 400);
    assert.equal((await post("seek", { position: 10 })).statusCode, 200);
    assert.equal(stream.status.state, "IDLE");
    await stream.stop();
    assert.equal((await app.inject(`/api/videos/${result.id}`)).statusCode, 200);
    assert.equal((await app.inject(`/api/videos/${result.id}/thumbnail`)).statusCode, 200);
    assert.equal(
      (
        await app.inject({
          method: "POST",
          url: "/api/videos/player/play",
          payload: { provider: "local", videoId: result.id },
        })
      ).statusCode,
      503,
    );
    assert.equal(
      (await app.inject({ method: "DELETE", url: `/api/videos/${result.id}` })).statusCode,
      200,
    );
  } finally {
    await app.close();
    db.close();
  }
});
