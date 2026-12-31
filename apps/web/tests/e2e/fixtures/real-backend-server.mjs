#!/usr/bin/env node
/**
 * Isolated real-backend orchestrator for Playwright E2E tests.
 * - Always runs an incremental Cargo build (respecting toolchain.sh and CARGO_TARGET_DIR)
 *   so the tested executable strictly matches the current source tree.
 * - Verifies port availability before launching to avoid silently talking to a stale process.
 * - Isolates environment variables via an explicit allowlist so production credentials or
 *   developer .env values are never inherited.
 * - Creates a dedicated temporary DATA_DIR and SQLite database (never touches dev/prod data).
 * - Seeds a non-admin `e2e_viewer` account for RBAC E2E tests.
 * - Exposes a loopback-only control server (`GET /info`, `POST /restart`) for restart recovery
 *   and physical file verification, guaranteeing cleanup on all exit paths.
 */
import { execFileSync, spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../../../../..");
const serverDir = path.join(repoRoot, "apps/server-rust");
const manifestPath = path.join(serverDir, "Cargo.toml");
const toolchainScript = path.join(repoRoot, "scripts/toolchain.sh");

const cargoProfile = process.env.E2E_CARGO_PROFILE === "release" ? "release" : "debug";
const backendPort = Number(process.env.E2E_BACKEND_PORT ?? 3039);
const controlPort = Number(process.env.E2E_CONTROL_PORT ?? 3040);
const adminUsername = process.env.E2E_ADMIN_USERNAME ?? "e2e_admin";
const adminPassword = process.env.E2E_ADMIN_PASSWORD ?? "e2e_admin_password_123";
const viewerUsername = process.env.E2E_VIEWER_USERNAME ?? "e2e_viewer";
const viewerPassword = process.env.E2E_VIEWER_PASSWORD ?? "e2e_viewer_password_123";

const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "soundbot-e2e-real-"));
const dbPath = path.join(dataDir, "database", "soundbot.sqlite");

let child = null;
let controlServer = null;
let shuttingDown = false;
let binaryPath = "";
let restartCount = 0;

/** Build an isolated environment for Cargo and the Rust test server (no prod secrets). */
function buildIsolatedEnv(extra = {}) {
  const allowlist = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TERM",
    "TZ",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "CARGO_TARGET_DIR",
    "RUSTFLAGS",
    "RUST_BACKTRACE",
    "MISE_DATA_DIR",
    "MISE_CONFIG_DIR",
    "XDG_CACHE_HOME",
  ];
  const env = {};

  for (const key of allowlist) {
    const val = process.env[key];
    if (val !== undefined) {
      env[key] = val;
    }
  }

  return { ...env, ...extra };
}

function resolveTargetDir() {
  const raw = execFileSync(
    "bash",
    [
      toolchainScript,
      "exec",
      "rust",
      "cargo",
      "metadata",
      "--no-deps",
      "--format-version",
      "1",
      "--manifest-path",
      manifestPath,
    ],
    {
      cwd: repoRoot,
      env: buildIsolatedEnv(),
      encoding: "utf8",
    },
  );
  const metadata = JSON.parse(raw);

  return metadata.target_directory;
}

function verifyPrecompiledBinary(candidatePath) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- explicit precompiled binary contract via E2E_BACKEND_BIN
  if (!fs.existsSync(candidatePath)) {
    throw new Error(`Precompiled E2E backend binary not found: ${candidatePath}`);
  }

  fs.accessSync(candidatePath, fs.constants.X_OK);

  const manifestFile = process.env.E2E_BACKEND_MANIFEST;
  if (manifestFile) {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- explicit manifest contract via E2E_BACKEND_MANIFEST
    const manifest = JSON.parse(fs.readFileSync(manifestFile, "utf8"));
    if (manifest.platform !== process.platform || manifest.arch !== process.arch) {
      throw new Error(
        `Precompiled binary platform/arch mismatch: manifest=${manifest.platform}/${manifest.arch}, host=${process.platform}/${process.arch}`,
      );
    }

    if (process.env.GITHUB_SHA && manifest.gitSha && manifest.gitSha !== process.env.GITHUB_SHA) {
      throw new Error(
        `Precompiled binary revision mismatch: manifest=${manifest.gitSha}, expected=${process.env.GITHUB_SHA}`,
      );
    }

    const actualSha256 = crypto
      .createHash("sha256")
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- explicit precompiled binary contract
      .update(fs.readFileSync(candidatePath))
      .digest("hex");
    if (manifest.sha256 && manifest.sha256 !== actualSha256) {
      throw new Error(
        `Precompiled binary SHA-256 mismatch: manifest=${manifest.sha256}, actual=${actualSha256}`,
      );
    }
  }

  binaryPath = candidatePath;
  process.stdout.write(`[e2e-backend] Using verified precompiled binary: ${binaryPath}\n`);
}

function ensureUpToDateBinary() {
  const precompiled = process.env.E2E_BACKEND_BIN;
  if (precompiled) {
    verifyPrecompiledBinary(precompiled);

    return;
  }

  if (process.env.E2E_NO_CARGO_BUILD === "1") {
    throw new Error(
      "E2E_NO_CARGO_BUILD=1 is set, but E2E_BACKEND_BIN was not provided. Run `node scripts/prepare-e2e-backend.mjs` before launching Playwright.",
    );
  }

  const targetDir = resolveTargetDir();
  const exeName = process.platform === "win32" ? "soundbot-server.exe" : "soundbot-server";
  binaryPath = path.join(targetDir, cargoProfile, exeName);

  const cargoArgs = [
    toolchainScript,
    "exec",
    "rust",
    "cargo",
    "build",
    "--locked",
    "--manifest-path",
    manifestPath,
    "--bin",
    "soundbot-server",
  ];
  if (cargoProfile === "release") {
    cargoArgs.push("--release");
  }

  process.stdout.write(
    `[e2e-backend] Ensuring up-to-date soundbot-server (${cargoProfile}) via incremental cargo build...\n`,
  );
  execFileSync("bash", cargoArgs, {
    cwd: repoRoot,
    env: buildIsolatedEnv(),
    stdio: "inherit",
  });

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- resolved from cargo metadata target_directory
  if (!fs.existsSync(binaryPath)) {
    throw new Error(`Expected compiled binary not found at ${binaryPath}`);
  }
}

function assertPortAvailable(port, label) {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.unref();
    probe.once("error", (err) => {
      reject(
        new Error(
          `Port conflict on 127.0.0.1:${port} (${label}): ${err.message}. Stop any stale process using this port.`,
        ),
      );
    });
    probe.once("listening", () => {
      probe.close(() => resolve());
    });
    probe.listen(port, "127.0.0.1");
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
    env: buildIsolatedEnv(),
    stdio: "inherit",
  });
}

async function waitForReady(proc, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs;

  while (Date.now() < deadline) {
    if (proc.exitCode !== null) {
      throw new Error(
        `soundbot-server (pid=${proc.pid}) exited prematurely with code ${proc.exitCode}`,
      );
    }

    try {
      const res = await fetch(`http://127.0.0.1:${backendPort}/api/ready`);
      if (res.ok) return;
    } catch {
      // Backend still starting
    }

    await new Promise((resolve) => setTimeout(resolve, 150));
  }

  throw new Error(
    `soundbot-server (pid=${proc.pid}) did not become ready on port ${backendPort} within ${timeoutMs}ms`,
  );
}

async function startBackend() {
  await assertPortAvailable(backendPort, "soundbot-server");

  const env = buildIsolatedEnv({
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
    TS_PORT: process.env.E2E_EXTERNAL_TS_PORT ?? "",
    TS_QUERY_PORT: process.env.E2E_EXTERNAL_TS_QUERY_PORT ?? "",
    TS_QUERY_USER: process.env.E2E_EXTERNAL_TS_QUERY_USER ?? "",
    TS_QUERY_PASSWORD: process.env.E2E_EXTERNAL_TS_QUERY_PASSWORD ?? "",
    DISCORD_BOT_TOKEN: process.env.E2E_EXTERNAL_DISCORD_TOKEN ?? "",
    DISCORD_GUILD_ID: process.env.E2E_EXTERNAL_DISCORD_GUILD_ID ?? "",
    LOG_LEVEL: process.env.E2E_BACKEND_LOG_LEVEL ?? "warn",
  });

  const proc = spawn(binaryPath, [], {
    cwd: serverDir,
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  child = proc;

  proc.stderr?.on("data", (chunk) => {
    if (process.env.E2E_BACKEND_VERBOSE === "1") {
      process.stderr.write(chunk);
    }
  });

  try {
    await waitForReady(proc);
    seedViewerUser();
  } catch (err) {
    await stopBackend();
    throw err;
  }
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

async function startControlServer() {
  await assertPortAvailable(controlPort, "e2e-control");

  const server = http.createServer(async (req, res) => {
    res.setHeader("Content-Type", "application/json");
    if (req.method === "GET" && req.url === "/info") {
      res.end(
        JSON.stringify({
          ok: true,
          backendPort,
          controlPort,
          dataDir,
          dbPath,
          binaryPath,
          pid: child?.pid ?? null,
          restartCount,
        }),
      );

      return;
    }

    if (req.method === "POST" && req.url === "/restart") {
      try {
        await stopBackend();
        await startBackend();
        restartCount += 1;
        res.end(JSON.stringify({ ok: true, pid: child?.pid ?? null, restartCount }));
      } catch (error) {
        res.statusCode = 500;
        res.end(JSON.stringify({ ok: false, error: String(error) }));
      }

      return;
    }

    res.statusCode = 404;
    res.end(JSON.stringify({ error: "not_found" }));
  });

  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(controlPort, "127.0.0.1", () => resolve());
  });
  controlServer = server;

  return server;
}

function cleanupSync() {
  if (controlServer) {
    try {
      controlServer.close();
    } catch {
      // ignore
    }

    controlServer = null;
  }

  if (child && !child.killed) {
    try {
      child.kill("SIGKILL");
    } catch {
      // ignore
    }

    child = null;
  }

  fs.rmSync(dataDir, { recursive: true, force: true });
}

async function shutdown(exitCode = 0) {
  if (shuttingDown) return;
  shuttingDown = true;

  try {
    if (controlServer) {
      controlServer.close();
      controlServer = null;
    }

    await stopBackend();
  } finally {
    fs.rmSync(dataDir, { recursive: true, force: true });
    process.exit(exitCode);
  }
}

process.on("SIGINT", () => void shutdown(0));
process.on("SIGTERM", () => void shutdown(0));
process.on("uncaughtException", (err) => {
  console.error("[e2e-backend] Uncaught exception:", err);
  void shutdown(1);
});
process.on("unhandledRejection", (reason) => {
  console.error("[e2e-backend] Unhandled rejection:", reason);
  void shutdown(1);
});
process.on("exit", cleanupSync);

try {
  ensureUpToDateBinary();
  await startBackend();
  await startControlServer();
  process.stdout.write(
    `[e2e-backend] Ready on http://127.0.0.1:${backendPort} (pid=${child?.pid}, control :${controlPort}, dataDir=${dataDir})\n`,
  );
} catch (err) {
  console.error("[e2e-backend] Startup failed:", err);
  await shutdown(1);
}
