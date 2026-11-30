import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const server = fileURLToPath(new URL("../", import.meta.url));
const root = fileURLToPath(new URL("../../../", import.meta.url));
const settings = {
  DATABASE_PATH: "data/database/soundbot.sqlite",
  SOUNDS_PATH: "data/sounds",
  IDENTITY_PATH: "data/identity",
  VIDEOS_PATH: "data/videos",
  VIDEO_THUMBNAILS_PATH: "data/video-thumbnails",
};
const script = `
  const { env } = await import(${JSON.stringify(new URL("../src/config/environment.ts", import.meta.url).href)});
  const { videoConfig } = await import(${JSON.stringify(new URL("../src/config/video.ts", import.meta.url).href)});
  process.stdout.write(JSON.stringify({ DATABASE_PATH:env.db,SOUNDS_PATH:env.sounds,IDENTITY_PATH:env.identity,VIDEOS_PATH:videoConfig.VIDEOS_PATH,VIDEO_THUMBNAILS_PATH:videoConfig.VIDEO_THUMBNAILS_PATH }));
`;
function paths(cwd: string, overrides: Record<string, string>) {
  const env = { ...process.env };
  delete env.DATA_PATH;

  for (const key of Object.keys(settings)) delete env[key];

  return JSON.parse(
    execFileSync(process.execPath, ["--import", "tsx", "--input-type=module", "-e", script], {
      cwd,
      env: { ...env, ...overrides },
      encoding: "utf8",
    }),
  ) as Record<string, string>;
}

void test("armazenamento padrão e relativo usa apps/server/data a partir de qualquer cwd", () => {
  const expected = Object.fromEntries(
    Object.entries(settings).map(([key, value]) => [key, join(server, value)]),
  );

  for (const cwd of [root, server]) {
    assert.deepEqual(paths(cwd, {}), expected);
    assert.deepEqual(paths(cwd, { DATA_PATH: "./data" }), expected);
    assert.deepEqual(paths(cwd, settings), expected);
  }
});
void test("armazenamento mantém overrides absolutos para volumes e testes isolados", () => {
  const directory = join(tmpdir(), "soundbot-custom-storage");
  const absolute = Object.fromEntries(
    Object.entries(settings).map(([key, value]) => [
      key,
      join(directory, value.replace(/^data\//, "")),
    ]),
  );
  assert.deepEqual(paths(root, { DATA_PATH: directory }), absolute);
  assert.deepEqual(paths(server, { DATA_PATH: directory }), absolute);
});
