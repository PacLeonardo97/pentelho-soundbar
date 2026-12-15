import { spawn } from "node:child_process";
import { readdirSync, watch } from "node:fs";
import { relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { writeOutput } from "../shared/cli-output.mjs";

const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));

const QUALITY = resolve(ROOT, "packages/code-quality");

const DEBOUNCE_MS = 30_000;
const RETRY_MS = 60_000;
const SHUTDOWN_TIMEOUT_MS = 20_000;

const COLORS = {
  blue: "\x1b[1;34m",
  green: "\x1b[1;32m",
  yellow: "\x1b[1;33m",
  red: "\x1b[1;31m",
  gray: "\x1b[90m",
  reset: "\x1b[0m",
};

const IGNORED = new Set([
  ".git",
  ".cache",
  ".turbo",
  ".venv",
  "node_modules",
  "target",
  "dist",
  "coverage",
  "data",
  "__pycache__",
]);

const ROOT_FILES = new Set([
  "Makefile",
  "mise.toml",
  "package.json",
  "package-lock.json",
  "turbo.json",
  "docker-compose.yml",
  "tsconfig.json",
  "tsconfig.eslint.json",
]);

const DIRECTORIES = [
  "apps/web",
  "apps/server-rust",
  "packages/shared",
  "packages/code-style",
  "packages/code-quality",
  "scripts",
  ".github",
  ".figma",
  ".lovable",
  ".vscode",
];

const watchers = new Map();
const pending = new Set();

let timer;
let activeChild;
let stopping = false;
let running = false;
let shutdownTimer;
let shutdownStatus = 0;
let refreshTimer;

function log(color, message) {
  writeOutput(`${COLORS[color]}[Code Quality]${COLORS.reset} ${message}`);
}

function normalize(path) {
  return path.split(sep).join("/");
}

function ignored(path) {
  return (
    path.split("/").some((part) => IGNORED.has(part)) ||
    /(^|\/)\.env($|\.)/.test(path) ||
    /\.(pyc|pyo|log|sqlite|sqlite3|tmp|swp)$/.test(path) ||
    /(^|\/)\.DS_Store$/.test(path)
  );
}

function schedule(delay = DEBOUNCE_MS) {
  clearTimeout(timer);

  if (running || stopping || pending.size === 0) {
    return;
  }

  timer = setTimeout(runAnalysis, delay);
}

function onChange(path) {
  if (stopping || ignored(path)) {
    return;
  }

  const firstChange = pending.size === 0;

  pending.add(path);

  if (firstChange) {
    log("yellow", `Source change detected: ${path}`);

    if (running) {
      log("gray", "Changes queued for the next analysis.");
    } else {
      log("blue", `Analysis scheduled after ${DEBOUNCE_MS / 1000}s of inactivity.`);
    }
  }

  schedule();
}

function runAnalysis() {
  if (running || stopping || pending.size === 0) {
    return;
  }

  running = true;

  const changes = [...pending];

  pending.clear();

  writeOutput();

  log("blue", `Starting incremental analysis (${changes.length} changed paths).`);

  log("gray", "Using centralized analysis orchestrator.");

  const child = spawn(process.execPath, ["scripts/analysis/analyze.mjs"], {
    cwd: QUALITY,
    env: process.env,
    stdio: "inherit",
  });

  activeChild = child;

  let spawnError;

  child.once("error", (error) => {
    spawnError = error;

    log("red", error.message);
  });

  child.once("close", (code) => {
    activeChild = undefined;
    running = false;

    clearTimeout(shutdownTimer);

    if (stopping) {
      if (code !== 0 && code !== 130) {
        shutdownStatus = 1;
      }

      finishShutdown();

      return;
    }

    if (code === 0 && !spawnError) {
      log("green", "Incremental analysis completed.");
      log("blue", "Dashboard: http://localhost:9000");

      if (pending.size > 0) {
        log("yellow", `${pending.size} additional changes queued.`);

        schedule();
      } else {
        log("blue", "Watching for source changes...");
      }

      return;
    }

    for (const path of changes) {
      pending.add(path);
    }

    log("yellow", `Analysis failed. Retrying in ${RETRY_MS / 1000}s.`);

    schedule(RETRY_MS);
  });
}

function discoverDirectories(absolute, discovered) {
  const path = normalize(relative(ROOT, absolute));

  if (ignored(path)) {
    return;
  }

  let entries;

  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Enumerate repository watcher directories.
    entries = readdirSync(absolute, {
      withFileTypes: true,
    });
  } catch (error) {
    if (error.code !== "ENOENT") {
      log("yellow", `Unable to inspect ${path}: ${error.message}`);
    }

    return;
  }

  discovered.add(absolute);

  for (const entry of entries) {
    if (!entry.isDirectory()) {
      continue;
    }

    const child = resolve(absolute, entry.name);

    discoverDirectories(child, discovered);
  }
}

function scheduleRefresh() {
  clearTimeout(refreshTimer);

  if (!stopping) {
    refreshTimer = setTimeout(refreshWatchers, 500);
  }
}

function addWatcher(absolute) {
  if (watchers.has(absolute)) {
    return;
  }

  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Monitor repository watcher directories.
    const watcher = watch(absolute, (event, filename) => {
      if (stopping) return;

      if (!filename) {
        onChange(normalize(relative(ROOT, absolute)) || "unknown-source-change");

        scheduleRefresh();

        return;
      }

      const path = normalize(relative(ROOT, resolve(absolute, filename)));

      if (ignored(path)) {
        return;
      }

      if (absolute === ROOT && !ROOT_FILES.has(path)) {
        if (event === "rename") {
          scheduleRefresh();
        }

        return;
      }

      onChange(path);

      if (event === "rename") {
        scheduleRefresh();
      }
    });

    watcher.on("error", (error) => {
      log("yellow", `Watcher error: ${error.message}`);

      watcher.close();
      watchers.delete(absolute);

      scheduleRefresh();
    });

    watchers.set(absolute, watcher);
  } catch (error) {
    log("yellow", `Unable to watch ${absolute}: ${error.message}`);
  }
}

function refreshWatchers() {
  if (stopping) {
    return;
  }

  const discovered = new Set([ROOT]);

  for (const directory of DIRECTORIES) {
    discoverDirectories(resolve(ROOT, directory), discovered);
  }

  for (const [absolute, watcher] of watchers) {
    if (!discovered.has(absolute)) {
      watcher.close();
      watchers.delete(absolute);
    }
  }

  for (const absolute of discovered) {
    addWatcher(absolute);
  }
}

function finishShutdown() {
  clearTimeout(shutdownTimer);

  if (shutdownStatus === 1) {
    log("red", "File watcher stopped with shutdown errors.");
  } else {
    log("green", "File watcher stopped.");
  }

  process.exitCode = shutdownStatus;
}

function shutdown(status) {
  if (stopping) return;

  stopping = true;
  shutdownStatus = status;

  clearTimeout(timer);
  clearTimeout(refreshTimer);

  pending.clear();

  for (const watcher of watchers.values()) {
    watcher.close();
  }

  watchers.clear();

  log("blue", "Source monitoring stopped.");

  if (!activeChild) {
    finishShutdown();

    return;
  }

  log("blue", "Waiting for active analysis to stop...");

  shutdownTimer = setTimeout(() => {
    if (activeChild) {
      shutdownStatus = 1;

      log("red", "Analysis shutdown timed out.");

      activeChild.kill("SIGKILL");
    }
  }, SHUTDOWN_TIMEOUT_MS);

  activeChild.kill("SIGTERM");
}

process.on("SIGINT", () => shutdown(130));
process.on("SIGTERM", () => shutdown(143));
process.on("SIGHUP", () => shutdown(129));

refreshWatchers();

log("green", "Automatic source monitoring enabled.");
log("blue", `Watched directories: ${watchers.size}`);
log("blue", `Debounce: ${DEBOUNCE_MS / 1000}s`);
log("blue", `Retry interval: ${RETRY_MS / 1000}s`);
log("blue", "Concurrent analysis sessions: 1");
log("blue", "Analysis engine: centralized");
log("blue", "Persistent cache: enabled");
log("blue", "Parallel checks: enabled");
log("blue", "Watching for source changes...");

// Reconcile changes that may have occurred during
// the initial analysis, before monitoring started.
pending.add("startup-reconciliation");
schedule();
