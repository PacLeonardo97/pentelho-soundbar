import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

process.env.DATA_PATH = mkdtempSync(join(tmpdir(), "soundbot-settings-api-"));
process.env.NODE_ENV = "test";
process.env.LOG_LEVEL = "silent";
process.env.ADMIN_PASSWORD = "fixture-password";
process.env.JWT_SECRET = "fixture-never-expose";

const { createApp } = await import("../src/app.js");
const { db } = await import("../src/core.js");

void test("API de settings exige login, persiste preferências e rejeita credenciais", async () => {
  const { app } = await createApp();
  try {
    assert.equal((await app.inject("/api/settings")).statusCode, 401);

    const login = await app.inject({
      method: "POST",
      url: "/api/auth/login",
      payload: { username: "admin", password: "fixture-password" },
    });
    assert.equal(login.statusCode, 200);

    const cookie = login.headers["set-cookie"];
    assert.equal(typeof cookie, "string");

    const headers = { cookie: String(cookie).split(";")[0] };
    const update = await app.inject({
      method: "PATCH",
      url: "/api/settings",
      headers,
      payload: {
        botName: "Configured bot",
        prefix: "!updated",
        volume: 25,
        musicVolume: 0,
        musicEnabled: false,
        maxUploadMb: 64,
        maxDurationSeconds: 600,
        host: "ts.example.local",
        port: 9988,
        torrentEnabled: true,
      },
    });
    assert.equal(update.statusCode, 200, update.body);

    const current = await app.inject({ url: "/api/settings", headers });
    const settings = current.json<{
      botName: string;
      prefix: string;
      volume: number;
      musicVolume: number;
      musicEnabled: boolean;
      maxUploadMb: number;
      maxDurationSeconds: number;
      host: string;
      port: number;
      torrentEnabled: boolean;
    }>();
    assert.equal(settings.botName, "Configured bot");
    assert.equal(settings.volume, 25);
    assert.equal(settings.musicVolume, 0);
    assert.equal(settings.musicEnabled, false);
    assert.equal(settings.maxUploadMb, 64);
    assert.equal(settings.maxDurationSeconds, 600);
    assert.equal(settings.host, "ts.example.local");
    assert.equal(settings.port, 9988);
    assert.equal(settings.torrentEnabled, true);
    assert.equal(current.body.includes("fixture-never-expose"), false);
    assert.equal(current.body.includes("fixture-password"), false);
    assert.equal(
      (db.prepare("SELECT value FROM settings WHERE key='app.botName'").get() as { value: string })
        .value,
      '"Configured bot"',
    );

    db.prepare(
      "INSERT INTO users(username,password_hash,role) SELECT 'viewer',password_hash,'viewer' FROM users WHERE username='admin'",
    ).run();

    const viewerLogin = await app.inject({
      method: "POST",
      url: "/api/auth/login",
      payload: { username: "viewer", password: "fixture-password" },
    });
    assert.equal(viewerLogin.statusCode, 200);

    const viewerCookie = viewerLogin.headers["set-cookie"];
    const viewerHeader = Array.isArray(viewerCookie) ? viewerCookie[0] : viewerCookie;
    assert.ok(viewerHeader);
    assert.equal(
      (
        await app.inject({
          method: "PATCH",
          url: "/api/settings",
          headers: { cookie: viewerHeader.split(";")[0] },
          payload: { botName: "Denied" },
        })
      ).statusCode,
      403,
    );

    for (const payload of [
      { volume: 101 },
      { host: "https://invalid-host" },
      { port: 70000 },
      { JWT_SECRET: "not-allowed" },
      { TS_PASSWORD: "not-allowed" },
    ]) {
      const response = await app.inject({
        method: "PATCH",
        url: "/api/settings",
        headers,
        payload,
      });
      assert.equal(response.statusCode, 400);
      assert.equal(response.body.includes("not-allowed"), false);
    }
  } finally {
    await app.close();
    db.close();
  }
});
