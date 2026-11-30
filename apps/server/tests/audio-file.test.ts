import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { inspectAudio } from "../src/audio-file.js";

void test("identifica formatos pelo conteúdo, não pela extensão enviada", async () => {
  const dir = mkdtempSync(join(tmpdir(), "soundbot-audio-"));
  try {
    const formats = [
      ["mp3", "libmp3lame", "audio/mpeg"],
      ["ogg", "libopus", "audio/ogg"],
      ["wav", "pcm_s16le", "audio/wav"],
      ["flac", "flac", "audio/flac"],
      ["m4a", "aac", "audio/mp4"],
    ] as const;

    for (const [extension, codec, mimeType] of formats) {
      const file = join(dir, `test.${extension}`);
      const encoded = spawnSync("ffmpeg", [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=0.3",
        "-c:a",
        codec,
        "-y",
        file,
      ]);
      assert.equal(encoded.status, 0, encoded.stderr.toString());

      const renamed = join(dir, `${extension}.upload`);
      copyFileSync(file, renamed);

      const result = await inspectAudio(renamed, 10);
      assert.equal(result.extension, extension);
      assert.equal(result.mimeType, mimeType);
      assert.ok(result.durationMs > 0);
    }

    const invalid = join(dir, "invalid.ogg");
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
    writeFileSync(invalid, "not audio");
    await assert.rejects(inspectAudio(invalid, 10), /Arquivo de áudio inválido/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
