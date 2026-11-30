import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

const root = resolve(import.meta.dirname, "../../..");
const dir = mkdtempSync(join(tmpdir(), "soundbot-auth-"));
const port = 3030 + Math.floor(Math.random() * 20000);
const base = `http://127.0.0.1:${port}`;
let child;
async function start(password) {
  child = spawn(process.execPath, ["apps/server/dist/index.js"], {
    cwd: root,
    env: {
      ...process.env,
      NODE_ENV: "production",
      SERVER_PORT: String(port),
      TS_HOST: "",
      DATABASE_PATH: join(dir, "db.sqlite"),
      SOUNDS_PATH: join(dir, "sounds"),
      IDENTITY_PATH: join(dir, "identity"),
      ADMIN_USERNAME: "admin",
      ADMIN_PASSWORD: password,
      JWT_SECRET: "test-secret",
      COOKIE_SECURE: "false",
    },
    stdio: "ignore",
  });

  for (let i = 0; i < 50; i++) {
    if (child.exitCode !== null) throw new Error(`Servidor terminou: ${child.exitCode}`);
    try {
      if ((await fetch(`${base}/api/health`)).ok) return;
    } catch {
      /* aguarda */
    }

    await delay(100);
  }

  throw new Error("Servidor não iniciou");
}

async function stop() {
  if (!child) return;

  const running = child;
  running.kill("SIGTERM");
  await new Promise((resolve) => running.once("exit", () => resolve()));
  child = undefined;
}

async function login(password) {
  return fetch(`${base}/api/auth/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ username: "admin", password }),
  });
}

test("login HTTP mantém sessão e atualização de ADMIN_PASSWORD funciona com banco persistente", async () => {
  try {
    await start("senha-antiga");

    const first = await login("senha-antiga");
    assert.equal(first.status, 200);

    const cookie = first.headers.get("set-cookie");
    assert.match(cookie, /HttpOnly/i);
    assert.doesNotMatch(cookie, /; Secure/i);

    const me = await fetch(`${base}/api/auth/me`, { headers: { cookie: cookie.split(";")[0] } });
    assert.equal(me.status, 200);
    await stop();
    await start("admin");
    assert.equal((await login("senha-antiga")).status, 401);
    assert.equal((await login("admin")).status, 200);
  } finally {
    await stop();
    rmSync(dir, { recursive: true, force: true });
  }
});
