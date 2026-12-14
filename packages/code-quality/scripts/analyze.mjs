import { spawn } from "node:child_process";
import { closeSync, mkdirSync, openSync, rmSync, statSync, writeSync as writeLog } from "node:fs";
import { resolve } from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath } from "node:url";

import { getFingerprint, invalidateCache, readCache, saveCache } from "./analysis-cache.mjs";
import { acquireAnalysisLock } from "./analysis-lock.mjs";
import { writeOutput } from "./cli-output.mjs";

const QUALITY = fileURLToPath(new URL("../", import.meta.url));

const LOGS = resolve(QUALITY, ".cache/logs");
const REPORTS = resolve(QUALITY, ".cache/reports");

const COLORS = {
  blue: "\x1b[1;34m",
  green: "\x1b[1;32m",
  yellow: "\x1b[1;33m",
  red: "\x1b[1;31m",
  gray: "\x1b[90m",
  reset: "\x1b[0m",
};

const CHECKS = [
  {
    command: "analyze:cpp",
    name: "Cppcheck",
    report: "cppcheck.xml",
  },
  {
    command: "coverage:frontend",
    name: "Frontend coverage",
    report: "frontend.lcov",
  },
  {
    command: "coverage:rust",
    name: "Rust coverage",
    report: "rust.lcov",
  },
  {
    command: "coverage:python",
    name: "Python coverage",
    report: "python.xml",
  },
];

const children = new Set();
const activeSteps = new Map();
const fingerprints = new Map();

const FORCE = process.argv.includes("--force");
const HEARTBEAT_MS = 10_000;

let stopping = false;
let shutdownTimer;

function log(color, message) {
  writeOutput(`${COLORS[color]}${message}${COLORS.reset}`);
}

function separator() {
  log("gray", "─".repeat(55));
}

function elapsed(started) {
  const seconds = Math.round((performance.now() - started) / 1000);

  const minutes = Math.floor(seconds / 60);

  return minutes > 0 ? `${minutes}m ${seconds % 60}s` : `${seconds}s`;
}

function heartbeat() {
  if (stopping || activeSteps.size === 0) return;

  const checksRunning = CHECKS.filter((step) => activeSteps.has(step.command)).length;

  writeOutput();

  if (checksRunning > 0) {
    log("gray", `Parallel checks still running: ${checksRunning}`);
  }

  for (const step of activeSteps.values()) {
    log("blue", `● ${step.name} still running (${elapsed(step.started)}).`);
  }

  log("gray", "Next status update in 10s.");
}

const heartbeatTimer = setInterval(heartbeat, HEARTBEAT_MS);

heartbeatTimer.unref();

function signalChild(child, signal) {
  if (!child.pid) return;

  try {
    if (process.platform === "win32") {
      child.kill(signal);
    } else {
      process.kill(-child.pid, signal);
    }
  } catch (error) {
    if (error.code !== "ESRCH") {
      log("yellow", error.message);
    }
  }
}

function shutdown() {
  if (stopping) return;

  stopping = true;
  process.exitCode = 130;

  log("yellow", "Stopping active analysis processes...");

  for (const child of children) {
    signalChild(child, "SIGTERM");
  }

  shutdownTimer = setTimeout(() => {
    for (const child of children) {
      signalChild(child, "SIGKILL");
    }
  }, 5_000);
}

process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);

function validReport(report) {
  if (!report) return true;

  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Inspect internally configured reports.
    const stat = statSync(resolve(REPORTS, report));

    return stat.isFile() && stat.size > 0;
  } catch {
    return false;
  }
}

function invalidateReport(report) {
  if (!report) return;

  rmSync(resolve(REPORTS, report), {
    force: true,
  });
}

function runStep(step, liveOutput = false) {
  return new Promise((_resolve) => {
    if (stopping) {
      _resolve({ ...step, success: false });

      return;
    }

    const started = performance.now();

    const logFile = resolve(LOGS, `${step.command.replaceAll(":", "-")}.log`);

    let descriptor;
    let child;

    try {
      invalidateReport(step.report);

      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Open internally configured analysis logs.
      descriptor = openSync(logFile, "w");

      log("blue", `● ${step.name} started.`);

      child = spawn("bash", ["-c", 'npm run --silent "$1"', "quality", step.command], {
        cwd: QUALITY,
        env: process.env,
        detached: process.platform !== "win32",
        stdio: liveOutput ? ["ignore", "pipe", "pipe"] : ["ignore", descriptor, descriptor],
      });
    } catch (error) {
      if (descriptor !== undefined) {
        closeSync(descriptor);
      }

      log("red", `✗ ${step.name}: ${error.message}`);

      _resolve({ ...step, success: false });

      return;
    }

    children.add(child);

    activeSteps.set(step.command, {
      name: step.name,
      started,
    });

    if (liveOutput) {
      const output = (chunk) => {
        process.stdout.write(chunk);

        try {
          // Preserve scanner and Quality Gate output.
          writeLog(descriptor, chunk);
        } catch (error) {
          log("yellow", `Log write failed: ${error.message}`);
        }
      };

      child.stdout.on("data", output);
      child.stderr.on("data", output);
    }

    let spawnError;

    child.once("error", (error) => {
      spawnError = error;
    });

    child.once("close", (code) => {
      children.delete(child);
      activeSteps.delete(step.command);
      closeSync(descriptor);

      const success = !stopping && !spawnError && code === 0 && validReport(step.report);

      if (!success) {
        invalidateReport(step.report);
      }

      log(
        success ? "green" : "red",
        `${success ? "✓" : "✗"} ${step.name} ` +
          `${success ? "completed" : "failed"} ` +
          `(${elapsed(started)}).`,
      );

      if (!success) {
        log("yellow", `Log: ${logFile}`);

        if (spawnError) {
          log("red", spawnError.message);
        }
      }

      _resolve({
        ...step,
        success,
        duration: elapsed(started),
      });
    });
  });
}

async function runCachedStep(step) {
  if (stopping) {
    return { ...step, success: false };
  }

  let before;

  try {
    before = getFingerprint(step.command);

    fingerprints.set(step.command, before);

    if (!FORCE && readCache(step.command, step.report, before)) {
      log("green", `✓ ${step.name}: cached report reused.`);

      return {
        ...step,
        success: true,
        cached: true,
        duration: "Cached",
      };
    }
  } catch (error) {
    log("yellow", `Cache unavailable for ${step.name}: ${error.message}`);
  }

  invalidateCache(step.command);

  const result = await runStep(step);

  if (result.success && before) {
    try {
      if (getFingerprint(step.command) !== before) {
        log("yellow", `${step.name}: source changed during analysis.`);

        invalidateReport(step.report);

        return {
          ...result,
          success: false,
        };
      }
    } catch (error) {
      log("yellow", `Fingerprint check failed: ${error.message}`);
      invalidateReport(step.report);

      return { ...result, success: false };
    }
  }

  return result;
}

function printSummary(results) {
  writeOutput();
  separator();

  log("blue", "ANALYSIS SUMMARY");

  separator();

  for (const result of results) {
    log(
      result.success ? "green" : "red",
      `${result.success ? "✓" : "✗"} ` +
        `${result.name.padEnd(24)} ` +
        `${result.duration ?? "N/A"}`,
    );
  }

  separator();
}

async function analyze() {
  const started = performance.now();

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Create the internal analysis directory.
  mkdirSync(LOGS, { recursive: true });
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Create the internal report directory.
  mkdirSync(REPORTS, { recursive: true });

  writeOutput();

  log("blue", "SONARQUBE · PARALLEL ANALYSIS");

  separator();

  log("gray", `Parallel checks: ${CHECKS.length}`);

  writeOutput();

  // Start all independent checks simultaneously.
  const results = await Promise.all(CHECKS.map((step) => runCachedStep(step)));

  if (stopping) return;

  printSummary(results);

  if (results.some((result) => !result.success)) {
    log("red", "Analysis postponed: one or more checks failed.");

    log("yellow", "Invalid reports will not be submitted to SonarQube.");

    process.exitCode = 1;

    return;
  }

  writeOutput();

  log("blue", "Consolidating analysis reports...");

  const normalized = await runStep(
    {
      command: "coverage:normalize",
      name: "Coverage normalization",
    },
    true,
  );

  if (stopping) return;

  if (!normalized.success) {
    process.exitCode = 1;

    return;
  }

  for (const step of CHECKS) {
    const before = fingerprints.get(step.command);

    if (!before) continue;

    try {
      if (!saveCache(step.command, step.report, before)) {
        log("yellow", `${step.name}: source changed before consolidation.`);

        invalidateReport(step.report);

        process.exitCode = 1;

        return;
      }
    } catch (error) {
      log("yellow", `Unable to save cache for ${step.name}: ${error.message}`);
    }
  }

  const scanner = await runStep(
    {
      command: "scan",
      name: "Sonar Scanner",
    },
    true,
  );

  if (stopping) return;

  if (!scanner.success) {
    process.exitCode = 1;

    return;
  }

  writeOutput();

  separator();

  log("green", "Analysis completed successfully.");

  log("gray", `Total execution time: ${elapsed(started)}`);

  separator();
}

try {
  const releaseLock = await acquireAnalysisLock({
    isStopping: () => stopping,
  });

  if (releaseLock) {
    try {
      if (!stopping) {
        await analyze();
      }
    } finally {
      await releaseLock();
    }
  }
} catch (error) {
  log("red", `Unexpected analysis error: ${error.message}`);

  shutdown();

  process.exitCode = 1;
} finally {
  clearInterval(heartbeatTimer);

  if (children.size === 0) {
    clearTimeout(shutdownTimer);
  }
}
