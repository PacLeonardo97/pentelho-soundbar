import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/** Generates a valid PCM 16-bit mono WAV buffer in pure JS (zero external dependency). */
export function buildSineWavBuffer(durationSec = 2, sampleRate = 16_000, freqHz = 440): Buffer {
  const numSamples = Math.floor(durationSec * sampleRate);
  const dataSize = numSamples * 2;
  const buf = Buffer.alloc(44 + dataSize);

  buf.write("RIFF", 0);
  buf.writeUInt32LE(36 + dataSize, 4);
  buf.write("WAVE", 8);
  buf.write("fmt ", 12);
  buf.writeUInt32LE(16, 16);
  buf.writeUInt16LE(1, 20); // PCM
  buf.writeUInt16LE(1, 22); // mono
  buf.writeUInt32LE(sampleRate, 24);
  buf.writeUInt32LE(sampleRate * 2, 28);
  buf.writeUInt16LE(2, 32);
  buf.writeUInt16LE(16, 34);
  buf.write("data", 36);
  buf.writeUInt32LE(dataSize, 40);

  for (let i = 0; i < numSamples; i++) {
    const sample = Math.round(Math.sin((2 * Math.PI * freqHz * i) / sampleRate) * 12_000);
    buf.writeInt16LE(sample, 44 + i * 2);
  }

  return buf;
}

export interface MediaFixtureSet {
  dir: string;
  wav2sBuffer: Buffer;
  wav4sBuffer: Buffer;
  kwsWavBuffer: Buffer;
  mp4Buffer: Buffer | null;
  invalidFileBuffer: Buffer;
  cleanup: () => void;
}

export function createMediaFixtures(): MediaFixtureSet {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "soundbot-e2e-media-"));
  const wav2sBuffer = buildSineWavBuffer(2, 48_000, 440);
  const wav4sBuffer = buildSineWavBuffer(4, 48_000, 523);
  const kwsWavBuffer = buildSineWavBuffer(1.2, 16_000, 330);
  const invalidFileBuffer = Buffer.from("not-a-valid-audio-or-video-file", "utf8");

  let mp4Buffer: Buffer | null;
  const mp4Path = path.join(dir, "sample-video-2s.mp4");

  try {
    execFileSync(
      "ffmpeg",
      [
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:s=320x180:d=2:r=15",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=2",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-shortest",
        mp4Path,
      ],
      { stdio: "ignore", timeout: 15_000 },
    );
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- temp path created via mkdtempSync in os.tmpdir()
    mp4Buffer = fs.readFileSync(mp4Path);
  } catch {
    mp4Buffer = null;
  }

  return {
    dir,
    wav2sBuffer,
    wav4sBuffer,
    kwsWavBuffer,
    mp4Buffer,
    invalidFileBuffer,
    cleanup: () => {
      fs.rmSync(dir, { recursive: true, force: true });
    },
  };
}

/** Probes media duration in seconds using ffprobe when available. */
export function probeDurationSeconds(filePath: string): number | null {
  try {
    const out = execFileSync(
      "ffprobe",
      [
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
        filePath,
      ],
      { encoding: "utf8", timeout: 10_000 },
    ).trim();
    const seconds = Number(out);

    return Number.isFinite(seconds) ? seconds : null;
  } catch {
    return null;
  }
}
