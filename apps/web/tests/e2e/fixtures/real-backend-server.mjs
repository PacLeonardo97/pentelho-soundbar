#!/usr/bin/env node
/**
 * Isolated real-backend orchestrator for Playwright E2E tests.
 * - Creates a dedicated temporary DATA_DIR and SQLite database (never touches dev/prod data).
 * - Starts the real Rust `soundbot-server` binary on a dedicated test port.
 * - Seeds a non-admin `e2e_viewer` account for RBAC E2E tests.
 * - Exposes a loopback-only control server (`POST /restart`, `GET /info`) so E2E tests
 *   can verify real backend restart recovery and inspect physical file cleanup.
 */
import { execFileSync, spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../../../../..");
const serverDir = path.join(repoRoot, "apps/server-rust");
const binaryPath = path.join(serverDir, "target/debug/soundbot-server");

const backendPort = Number(process.env.E2E_BACKEND_PORT ?? 3039);
const controlPort = Number(process.env.E2E_CONTROL_PORT ?? 3040);
const adminUsername = process.env.E2E_ADMIN_USERNAME ?? "e2e_admin";
const adminPassword = process.env.E2E_ADMIN_PASSWORD ?? "e2e_admin_password_123";
const viewerUsername = process.env.E2E_VIEWER_USERNAME ?? "e2e_viewer";
const viewerPassword = process.env.E2E_VIEWER_PASSWORD ?? "e2e_viewer_password_123";

const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "soundbot-e2e-real-"));
const dbPath = path.join(dataDir, "database", "soundbot.sqlite");

let child = null;
let shuttingDown = false;

function ensureBinary() {
  if (fs.existsSync(binaryPath)) return;
  process.stdout.write("[e2e-backend] Building soundbot-server binary...\n");
  execFileSync("cargo", ["build", "--manifest-path", path.join(serverDir, "Cargo.toml")], {
    cwd: repoRoot,
    stdio: "inherit",
  });
}

function hashNodeScrypt(password) {
  const salt = crypto.randomUUID();
  const derived = crypto.scryptSync(password, salt, 64, { N: 16384, r: 8, p: 1 });

  return `${salt}:${derived.toString("hex")}`;
}

function seedViewerUser() {
  const passwordHash = hashNodeScrypt(viewerPassword);
  const py = [
    "import sqlite3, sys",
    "conn = sqlite3.connect(sys.argv[1])",
    "conn.execute(\"INSERT OR IGNORE INTO users(username, password_hash, role) VALUES (?, ?, 'user')\", (sys.argv[2], sys.argv[3]))",
    "conn.commit()",
    "conn.close()",
  ].join("\n");
  execFileSync("python3", ["-c", py, dbPath, viewerUsername, passwordHash], {
    stdio: "inherit",
  });
}

async function waitForReady(timeoutMs = 25_000) {
  const deadline = Date.now() + timeoutMs;

  while (Date.now() < deadline) {
    try {
      const res = await fetch(`http://127.0.0.1:${backendPort}/api/ready`);
      if (res.ok) return;
    } catch {
      // Backend still starting
    }

    await new Promise((resolve) => setTimeout(resolve, 150));
  }

  throw new Error(
    `soundbot-server did not become ready on port ${backendPort} within ${timeoutMs}ms`,
  );
}

async function startBackend() {
  const env = {
    ...process.env,
    NODE_ENV: "test",
    PORT: String(backendPort),
    DATA_DIR: dataDir,
    DATABASE_FILE: dbPath,
    ADMIN_USERNAME: adminUsername,
    ADMIN_PASSWORD: adminPassword,
    JWT_SECRET: "e2e-test-jwt-secret-key-32-bytes-minimum",
    COOKIE_SECURE: "false",
    AUTO_CHANNEL_ENABLED: "false",
    TS_HOST: process.env.E2E_EXTERNAL_TS_HOST ?? "",
    DISCORD_BOT_TOKEN: process.env.E2E_EXTERNAL_DISCORD_TOKEN ?? "",
    LOG_LEVEL: process.env.E2E_BACKEND_LOG_LEVEL ?? "warn",
  };

  child = spawn(binaryPath, [], {
    cwd: serverDir,
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });

  child.stderr?.on("data", (chunk) => {
    if (process.env.E2E_BACKEND_VERBOSE === "1") {
      process.stderr.write(chunk);
    }
  });

  await waitForReady();
  seedViewerUser();
}

async function stopBackend() {
  if (!child || child.killed) return;

  const proc = child;
  child = null;

  await new Promise((resolve) => {
    const timer = setTimeout(() => {
      try {
        proc.kill("SIGKILL");
      } catch {
        // already exited
      }

      resolve();
    }, 5_000);

    proc.once("exit", () => {
      clearTimeout(timer);
      resolve();
    });

    try {
      proc.kill("SIGTERM");
    } catch {
      clearTimeout(timer);
      resolve();
    }
  });
}

function startControlServer() {
  const server = http.createServer(async (req, res) => {
    res.setHeader("Content-Type", "application/json");
    if (req.method === "GET" && req.url === "/info") {
      res.end(JSON.stringify({ ok: true, backendPort, dataDir, dbPath }));

      return;
    }

    if (req.method === "POST" && req.url === "/restart") {
      try {
        await stopBackend();
        await startBackend();
        res.end(JSON.stringify({ ok: true }));
      } catch (error) {
        res.statusCode = 500;
        res.end(JSON.stringify({ ok: false, error: String(error) }));
      }

      return;
    }

    res.statusCode = 404;
    res.end(JSON.stringify({ error: "not_found" }));
  });

  server.listen(controlPort, "127.0.0.1");

  return server;
}

async function shutdown() {
  if (shuttingDown) return;
  shuttingDown = true;
  await stopBackend();
  fs.rmSync(dataDir, { recursive: true, force: true });
  process.exit(0);
}

process.on("SIGINT", () => void shutdown());
process.on("SIGTERM", () => void shutdown());

ensureBinary();
await startBackend();

const control = startControlServer();
process.stdout.write(
  `[e2e-backend] Ready on http://127.0.0.1:${backendPort} (control :${controlPort}, dataDir=${dataDir})\n`,
);

process.on("exit", () => {
  control.close();
  fs.rmSync(dataDir, { recursive: true, force: true });
});
