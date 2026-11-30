import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import Database from "better-sqlite3";

import {
  classifyMusicInput,
  SpotifyProvider,
  YouTubeMusicProvider,
  YouTubeProvider,
  ytdlpJson,
} from "../src/music.js";

void test("identifica URLs de música suportadas sem acessar a rede", () => {
  const yt = new YouTubeProvider(),
    ym = new YouTubeMusicProvider(),
    sp = new SpotifyProvider();
  assert.equal(yt.supportsUrl(classifyMusicInput("https://youtu.be/abcdefghijk")!), true);
  assert.equal(
    ym.supportsUrl(classifyMusicInput("https://music.youtube.com/watch?v=abcdefghijk")!),
    true,
  );
  assert.equal(
    sp.supportsUrl(classifyMusicInput("https://open.spotify.com/track/1234567890123456789012")!),
    true,
  );
  assert.equal(classifyMusicInput("Daft Punk Get Lucky"), null);
});
void test("rejeita hosts, portas e credenciais não permitidos", () => {
  for (const url of [
    "http://youtube.com/watch?v=abcdefghijk",
    "https://youtube.com.evil.test/watch?v=abcdefghijk",
    "https://127.0.0.1/",
    "https://youtube.com:443/watch?v=abcdefghijk",
    "https://user:pass@youtube.com/watch?v=abcdefghijk",
  ])
    assert.throws(() => classifyMusicInput(url));
});
void test("migration de música preserva dados existentes", () => {
  const db = new Database(":memory:");
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
  db.exec(readFileSync(new URL("../migrations/001_initial.sql", import.meta.url), "utf8"));
  db.prepare(
    "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('teste','teste.mp3','teste.mp3','teste.mp3','audio/mpeg',1,1000)",
  ).run();
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
  db.exec(readFileSync(new URL("../migrations/002_music.sql", import.meta.url), "utf8"));
  assert.equal((db.prepare("SELECT count(*) n FROM sounds").get() as { n: number }).n, 1);
  db.prepare(
    "INSERT INTO music_tracks(provider,provider_id,title,artist,url) VALUES ('youtube','abcdefghijk','Título','Artista','https://www.youtube.com/watch?v=abcdefghijk')",
  ).run();
  assert.equal((db.prepare("SELECT count(*) n FROM music_tracks").get() as { n: number }).n, 1);
  db.close();
});
void test("yt-dlp encerrado por timeout informa a causa em vez de null", async () => {
  const dir = mkdtempSync(join(tmpdir(), "music-test-"));
  const file = join(dir, "slow.sh");
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
  writeFileSync(file, "#!/bin/sh\nexec sleep 10\n");
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
  chmodSync(file, 0o700);

  const previousPath = process.env.YTDLP_PATH,
    previousTimeout = process.env.MUSIC_SEARCH_TIMEOUT_SECONDS;
  process.env.YTDLP_PATH = file;
  process.env.MUSIC_SEARCH_TIMEOUT_SECONDS = "1";
  try {
    await assert.rejects(ytdlpJson("ytsearch1:Love Is Gone"), /Busca excedeu 1 segundos/);
  } finally {
    if (previousPath === undefined) delete process.env.YTDLP_PATH;
    else process.env.YTDLP_PATH = previousPath;
    if (previousTimeout === undefined) delete process.env.MUSIC_SEARCH_TIMEOUT_SECONDS;
    else process.env.MUSIC_SEARCH_TIMEOUT_SECONDS = previousTimeout;
    rmSync(dir, { recursive: true, force: true });
  }
});
void test("yt-dlp mostra o erro original do provedor", async () => {
  const dir = mkdtempSync(join(tmpdir(), "music-test-"));
  const file = join(dir, "failed.sh");
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
  writeFileSync(file, '#!/bin/sh\necho "ERROR: rede indisponivel" >&2\nexit 1\n');
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
  chmodSync(file, 0o700);

  const previous = process.env.YTDLP_PATH;
  process.env.YTDLP_PATH = file;
  try {
    await assert.rejects(ytdlpJson("ytsearch1:Love Is Gone"), /rede indisponivel/);
  } finally {
    if (previous === undefined) delete process.env.YTDLP_PATH;
    else process.env.YTDLP_PATH = previous;
    rmSync(dir, { recursive: true, force: true });
  }
});
