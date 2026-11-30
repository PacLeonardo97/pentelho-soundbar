import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mock, test } from "node:test";

import Database from "better-sqlite3";

import { parseEnvironment } from "../src/config/env.js";
import { operationalDefaults, operationalSchema } from "../src/config/operational.js";
import { settings, settingsDefaults, settingsSchema } from "../src/config/settings.js";
import { musicProviders, musicSearch } from "../src/modules/music/providers/music-providers.js";
import { SettingsRepository } from "../src/modules/settings/repositories/settings-repository.js";
import { SettingsService } from "../src/modules/settings/services/settings-service.js";

function fixture() {
  const db = new Database(":memory:");
  db.exec(
    "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT DEFAULT CURRENT_TIMESTAMP)",
  );

  const repository = new SettingsRepository(db);

  return { db, repository, service: new SettingsService(repository) };
}

void test("ambiente valida portas, flags, timezone e produção sem expor segredos", () => {
  assert.equal(parseEnvironment({ TS_HOST: "teamspeak-server" }).TS_QUERY_HOST, "teamspeak-server");
  assert.equal(parseEnvironment({}).DATA_PATH, "./data");
  assert.equal(parseEnvironment({ TS_QUERY_PROTOCOL: "raw" }).TS_QUERY_PORT, 10011);
  assert.throws(
    () =>
      parseEnvironment({
        DATABASE_PATH: "/one/database/soundbot.sqlite",
        SOUNDS_PATH: "/two/sounds",
      }),
    /divergentes/,
  );

  for (const input of [
    { TS_PORT: "0" },
    { WEB_PORT: "65536" },
    { LOG_LEVEL: "invalid" },
    { TZ: "invalid-zone" },
    { NODE_ENV: "production" },
    { COOKIE_SECURE: "yes" },
  ])
    assert.throws(() => parseEnvironment(input));

  const secret = "credential-never-log-this";
  assert.throws(
    () => parseEnvironment({ WEBRTC_TURN_URL: secret }),
    (error: Error) => !error.message.includes(secret),
  );
  assert.equal(
    parseEnvironment({ NODE_ENV: "production", ADMIN_PASSWORD: secret, JWT_SECRET: secret })
      .NODE_ENV,
    "production",
  );
});
void test("settings inicializa defaults tipados e migra todas as preferências legadas sem credenciais", () => {
  const { db, service, repository } = fixture();
  try {
    const secret = "never-persist-credentials";
    const migrated = service.initialize({
      TS_BOT_NAME: "Migrated",
      COMMAND_PREFIX: "!custom",
      MUSIC_DEFAULT_VOLUME: "0",
      VIDEO_ENABLED: "true",
      TTS_LANGUAGE: "pt-PT",
      VIDEO_MAX_STORAGE_SIZE_GB: "80",
      JWT_SECRET: secret,
      TS_QUERY_PASSWORD: secret,
      ADMIN_PASSWORD: secret,
    });
    assert.equal(migrated.botName, "Migrated");
    assert.equal(migrated.musicVolume, 0);
    assert.equal(migrated.videoEnabled, true);
    assert.equal(migrated.ttsLanguage, "pt-PT");
    assert.equal(migrated.videoMaxStorageSizeGb, 80);
    assert.equal(repository.get("configuration.version"), "1");
    assert.equal(
      JSON.stringify(db.prepare("SELECT * FROM settings").all()).includes(secret),
      false,
    );
    assert.equal(settingsSchema.partial().safeParse({ JWT_SECRET: secret }).success, false);
  } finally {
    db.close();
  }
});
void test("banco prevalece sobre env e defaults; reinicialização é idempotente", () => {
  const { db, service, repository } = fixture();
  try {
    repository.insert("app.botName", "Stored");
    repository.set("music_volume", 65);
    repository.insert("auto_channel", { enabled: false, idleTimeoutSeconds: 120 });
    service.initialize({
      TS_BOT_NAME: "Ignored",
      MUSIC_DEFAULT_VOLUME: "30",
      AUTO_CHANNEL_MANAGEMENT_ENABLED: "true",
      AUTO_CHANNEL_JOIN_DELAY_SECONDS: "45",
    });
    assert.equal(service.current().botName, "Stored");
    assert.equal(service.current().musicVolume, 65);
    assert.equal(JSON.parse(repository.get("auto_channel")!).idleTimeoutSeconds, 120);
    service.update({ prefix: "!saved", musicVolume: 22 });

    const before = db.prepare("SELECT * FROM settings ORDER BY key").all();
    service.initialize({
      TS_BOT_NAME: "Other",
      COMMAND_PREFIX: "!lost",
      MUSIC_DEFAULT_VOLUME: "99",
    });
    assert.deepEqual(db.prepare("SELECT * FROM settings ORDER BY key").all(), before);
    assert.equal(service.current().prefix, "!saved");
    assert.equal(JSON.parse(repository.get("configuration.autoDefaults")!).joinDelaySeconds, 45);
    assert.equal(service.current().musicVolume, 22);
  } finally {
    db.close();
  }
});
void test("defaults e limites legados preservam valores, validam limites e fazem rollback", () => {
  const { db, service, repository } = fixture();
  try {
    assert.equal(
      operationalSchema.safeParse({ ...operationalDefaults, VIDEO_DEFAULT_FPS: 61 }).success,
      false,
    );
    assert.throws(() => service.initialize({ VIDEO_MAX_UPLOAD_SIZE_MB: "99999" }));
    assert.equal((db.prepare("SELECT COUNT(*) n FROM settings").get() as { n: number }).n, 0);
    assert.deepEqual(service.initialize({ VIDEO_DEFAULT_WIDTH: "640" }), settingsDefaults);

    const stored = repository.get("configuration.operational");
    assert.equal(JSON.parse(stored!).VIDEO_DEFAULT_WIDTH, 640);
    service.initialize({ VIDEO_DEFAULT_WIDTH: "1280" });
    assert.equal(repository.get("configuration.operational"), stored);
    assert.throws(() => service.update({ volume: 101 }));
    assert.equal(service.current().volume, 50);
  } finally {
    db.close();
  }
});

void test("flags persistidas controlam providers e invalidam resultados de cache por configuração", async () => {
  const previous = { ...settings };
  const youtube = musicProviders.find((provider) => provider.name === "youtube")!;
  const search = mock.method(youtube, "search", () =>
    Promise.resolve([
      {
        provider: "youtube" as const,
        providerId: "abcdefghijk",
        title: "Fixture",
        artist: "Test",
        album: null,
        durationMs: 1000,
        thumbnail: null,
        url: "https://www.youtube.com/watch?v=abcdefghijk",
        playable: true,
        type: "track" as const,
      },
    ]),
  );
  try {
    Object.assign(settings, {
      musicEnabled: true,
      youtubeEnabled: true,
      youtubeMusicEnabled: false,
      spotifyEnabled: false,
    });
    assert.equal((await musicSearch("configuration-cache-fixture", "youtube")).length, 1);
    settings.youtubeEnabled = false;
    assert.deepEqual(await musicSearch("configuration-cache-fixture", "youtube"), []);
    assert.equal(search.mock.callCount(), 1);
    await assert.rejects(musicSearch("https://www.youtube.com/watch?v=abcdefghijk"), /Provedor/);
    settings.musicEnabled = false;
    await assert.rejects(musicSearch("configuration-cache-fixture"), /desativado/);
  } finally {
    Object.assign(settings, previous);
    mock.restoreAll();
  }
});

void test("mock de settings mantém todos os campos públicos tipados sem credenciais", () => {
  const script = `
    import assert from 'node:assert/strict';
    const { mockApi } = await import(${JSON.stringify(new URL("../../web/src/mocks/mockApi.ts", import.meta.url).href)});
    const { settingsSchema, settingsDefaults } = await import(${JSON.stringify(new URL("../src/config/settings.ts", import.meta.url).href)});
    const response = await mockApi('/settings');
    settingsSchema.parse(Object.fromEntries(Object.keys(settingsDefaults).map(key => [key,response[key]])));
    assert.equal(response.debugMock,true);
    for (const key of ['JWT_SECRET','ADMIN_PASSWORD','TS_PASSWORD','SPOTIFY_CLIENT_SECRET']) assert.equal(key in response,false);
    process.exit(0);
  `;
  execFileSync(process.execPath, ["--import", "tsx", "--input-type=module", "-e", script], {
    timeout: 10000,
  });
});
