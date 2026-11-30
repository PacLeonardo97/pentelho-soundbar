import assert from "node:assert/strict";
import { test } from "node:test";

import { AudioFrameClock } from "../src/audio-clock.js";

void test("espera pelo primeiro PCM sem avançar ou acelerar os quadros iniciais", async () => {
  let now = 0;
  const waits: number[] = [];
  const clock = new AudioFrameClock(
    () => now,
    async (ms) => {
      waits.push(ms);
      now += ms;
    },
  );
  now = 8_000; // yt-dlp e FFmpeg demoraram para produzir o primeiro quadro
  await clock.wait();
  assert.deepEqual(waits, []);
  await clock.wait();
  await clock.wait();
  assert.deepEqual(waits, [20, 20]);
  assert.equal(now, 8_040);
});

void test("retoma o ritmo normal após atraso na fonte ou pausa", async () => {
  let now = 0;
  const waits: number[] = [];
  const clock = new AudioFrameClock(
    () => now,
    async (ms) => {
      waits.push(ms);
      now += ms;
    },
  );
  await clock.wait();
  now = 5_000; // a fonte parou de entregar dados por cinco segundos
  await clock.wait();
  await clock.wait();
  assert.deepEqual(waits, [20]);
  clock.reset();
  now = 9_000;
  await clock.wait();
  await clock.wait();
  assert.deepEqual(waits, [20, 20]);
});
