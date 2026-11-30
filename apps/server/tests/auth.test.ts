import assert from "node:assert/strict";
import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

const root = resolve(import.meta.dirname, "../../..");
const dir = mkdtempSync(join(tmpdir(), "soundbot-auth-"));
const port = 3030 + Math.floor(Math.random() * 20000);
const base = `http://127.0.0.1:${port}`;
let child: ChildProcess | undefined;
async function start(password: string) {
  child = spawn(
    process.execPath,
    [
      "--import",
      "tsx",
      "--input-type=module",
      "-e",
      `const { createApp } = await import("./apps/server/src/app.ts"); const { app } = await createApp(); await app.listen({ port: ${port}, host: "127.0.0.1" });`,
    ],
    {
      cwd: root,
      env: {
        ...process.env,
        NODE_ENV: "production",
        DATA_PATH: dir,
        TS_HOST: "",
        ADMIN_USERNAME: "admin",
        ADMIN_PASSWORD: password,
        JWT_SECRET: "test-secret",
        COOKIE_SECURE: "false",
      },
      stdio: "ignore",
    },
  );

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
  await new Promise<void>((resolve) => running.once("exit", () => resolve()));
  child = undefined;
}

async function login(password: string) {
  return fetch(`${base}/api/auth/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ username: "admin", password }),
  });
}

void test("login HTTP mantém sessão e atualização de ADMIN_PASSWORD funciona com banco persistente", async () => {
  try {
    await start("senha-antiga");

    const first = await login("senha-antiga");
    assert.equal(first.status, 200);

    const cookie = first.headers.get("set-cookie")!;
    assert.match(cookie, /HttpOnly/i);
    assert.doesNotMatch(cookie, /; Secure/i);

    const me = await fetch(`${base}/api/auth/me`, { headers: { cookie: cookie.split(";")[0] } });
    assert.equal(me.status, 200);

    for (const path of ["/videos", "/videos/history", "/videos/queue"]) {
      const response = await fetch(`${base}/api${path}?page=1&limit=20`, {
        headers: { cookie: cookie.split(";")[0] },
      });
      assert.equal(response.status, 200, path);
      assert.deepEqual(await response.json(), {
        data: [],
        meta: {
          page: 1,
          limit: 20,
          total: 0,
          totalPages: 0,
          hasNextPage: false,
          hasPreviousPage: false,
        },
      });

      const invalid = await fetch(`${base}/api${path}?page=0`, {
        headers: { cookie: cookie.split(";")[0] },
      });
      assert.equal(invalid.status, 400, path);
      assert.equal((await fetch(`${base}/api${path}`)).status, 401, path);
    }

    const settings = await fetch(`${base}/api/auto-channel/settings`, {
      headers: { cookie: cookie.split(";")[0] },
    });
    assert.equal(settings.status, 200);

    const current = (await settings.json()) as Record<string, unknown>;
    assert.equal(current.idleTimeoutSeconds, 300);

    const updated = { ...current, idleTimeoutSeconds: 120, ignoredChannels: ["AFK"] };
    const patch = await fetch(`${base}/api/auto-channel/settings`, {
      method: "PATCH",
      headers: { cookie: cookie.split(";")[0], "content-type": "application/json" },
      body: JSON.stringify(updated),
    });
    assert.equal(patch.status, 200);

    const invalid = await fetch(`${base}/api/auto-channel/settings`, {
      method: "PATCH",
      headers: { cookie: cookie.split(";")[0], "content-type": "application/json" },
      body: JSON.stringify({ ...updated, pollIntervalSeconds: 0 }),
    });
    assert.equal(invalid.status, 400);
    assert.equal(
      (
        await fetch(`${base}/api/auto-channel/status`, {
          headers: { cookie: cookie.split(";")[0] },
        })
      ).status,
      200,
    );
    await stop();
    await start("admin");
    assert.equal((await login("senha-antiga")).status, 401);

    const second = await login("admin");
    assert.equal(second.status, 200);

    const persisted = await fetch(`${base}/api/auto-channel/settings`, {
      headers: { cookie: second.headers.get("set-cookie")!.split(";")[0] },
    });
    assert.equal(((await persisted.json()) as Record<string, unknown>).idleTimeoutSeconds, 120);
  } finally {
    await stop();
    rmSync(dir, { recursive: true, force: true });
  }
});
