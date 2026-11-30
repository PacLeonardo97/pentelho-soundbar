import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

const directory = mkdtempSync(join(tmpdir(), "soundbot-prebuffer-"));
process.env.DATABASE_PATH = join(directory, "test.sqlite");
process.env.SOUNDS_PATH = join(directory, "sounds");
process.env.IDENTITY_PATH = join(directory, "identity");

const wave = join(directory, "audio.wav");
execFileSync("ffmpeg", [
  "-hide_banner",
  "-loglevel",
  "error",
  "-f",
  "lavfi",
  "-i",
  "sine=frequency=440:duration=2",
  "-ar",
  "48000",
  "-ac",
  "2",
  wave,
]);

const provider = join(directory, "provider");
// eslint-disable-next-line security/detect-non-literal-fs-filename -- Executable fixture under a fresh mkdtemp directory.
writeFileSync(
  provider,
  `#!/usr/bin/env node\nimport('node:fs').then(fs=>fs.createReadStream(${JSON.stringify(wave)}).pipe(process.stdout));\n`,
  { mode: 0o700 },
);
process.env.YTDLP_PATH = provider;

const { Playback, ts, db } = await import("../src/core.js");

async function waitFor(predicate: () => boolean) {
  const deadline = Date.now() + 10000;

  while (!predicate()) {
    if (Date.now() > deadline) throw new Error("Timeout esperando reprodução");
    await delay(20);
  }
}

function fixture() {
  const playback = new Playback();
  playback.queue = [];
  playback.queueSuspended = false;
  ts.status = { connected: true, channelId: "1", error: null };

  const original = ts.send;
  let frames = 0;
  ts.send = (frame) => {
    if (frame.length) frames++;
  };

  const events: Array<{ type: string; payload: unknown }> = [];
  playback.onChange = (type, payload) => events.push({ type, payload });
  db.prepare(
    "INSERT OR IGNORE INTO music_tracks(id,provider,provider_id,title,artist,url,playable,duration_ms) VALUES (900,'youtube','test','Fixture','Test','https://www.youtube.com/watch?v=abcdefghijk',1,2000)",
  ).run();

  const enqueue = (id: string) =>
    playback.enqueue({ id, soundId: 0, musicId: 900, requestedBy: "test", source: "web" });

  return {
    playback,
    events,
    enqueue,
    get frames() {
      return frames;
    },
    close: () => {
      playback.queue = [];
      playback.stop();
      ts.send = original;
    },
  };
}

void test("duas músicas usam PCM pré-decodificado da próxima faixa e preservam todos os quadros", async () => {
  const x = fixture();
  try {
    x.enqueue("first");
    x.enqueue("second");
    await waitFor(() => x.events.some((e) => e.type === "playback.prebuffer.started"));
    assert.equal(x.playback.current?.id, "first");
    await waitFor(() => x.events.filter((e) => e.type === "playback.finished").length === 2);

    const used = x.events.find((e) => e.type === "playback.prebuffer.used");
    assert.ok(used);
    assert.ok((used.payload as { bufferedBytes: number }).bufferedBytes > 0);

    const preparedAt = x.events.findIndex((e) => e.type === "playback.prebuffer.started");
    assert.ok(preparedAt < x.events.findIndex((e) => e.type === "playback.finished"));
    assert.equal(x.frames, 200); // 2 x 2s / 20ms, including the beginning of both songs
    assert.equal(
      x.events.some((e) => e.type === "playback.error"),
      false,
    );
  } finally {
    x.close();
  }
});

void test("parar cancela o pré-buffer e pular não reutiliza dados da faixa descartada", async () => {
  const x = fixture();
  try {
    x.enqueue("skip-first");
    x.enqueue("skip-second");
    await waitFor(() => x.events.some((e) => e.type === "playback.prebuffer.started"));
    x.playback.skip();
    await waitFor(() => x.events.some((e) => e.type === "playback.finished"));
    assert.equal(
      x.events.some((e) => e.type === "playback.prebuffer.used"),
      false,
    );
    assert.equal(
      x.events.some((e) => e.type === "playback.error"),
      false,
    );
    x.enqueue("stop-first");
    x.enqueue("stop-second");
    await waitFor(() => x.playback.current?.id === "stop-first");
    x.playback.suspendForIdle();
    await waitFor(() => x.playback.current === null);
    assert.equal(x.playback.queue[0]?.id, "stop-second");
  } finally {
    x.close();
  }
});
