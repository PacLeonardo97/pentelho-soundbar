import { execFileSync, spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { performance } from "node:perf_hooks";

import { acquireAnalysisLock } from "../shared/analysis-lock.mjs";
import { writeOutput } from "../shared/cli-output.mjs";
import {
  fingerprint,
  initializeCache,
  invalidateCache,
  LOGS,
  QUALITY,
  readCache,
  ROOT,
  saveResult,
} from "./security-cache.mjs";

// eslint-disable-next-line security/detect-non-literal-fs-filename -- Read versioned security configuration.
const config = JSON.parse(readFileSync(resolve(QUALITY, "security.json"), "utf8"));

const FORCE = process.argv.includes("--force");

const COLORS = {
  blue: "\x1b[1;34m",
  green: "\x1b[1;32m",
  yellow: "\x1b[1;33m",
  red: "\x1b[1;31m",
  gray: "\x1b[90m",
  reset: "\x1b[0m",
};

const PYTHON = resolve(QUALITY, ".cache/python/bin/python");

const TOOLS = {
  npm: {
    command: "npm",
    versionArgs: ["--version"],
    args: ["audit", "--json"],
    cwd: ROOT,
  },
  rust: {
    command: "cargo",
    versionArgs: ["audit", "--version"],
    args: ["audit", "--json"],
    cwd: resolve(ROOT, "apps/server-rust"),
  },
  python: {
    command: PYTHON,
    versionArgs: ["-m", "pip_audit", "--version"],
    args: [
      "-m",
      "pip_audit",
      "--requirement",
      resolve(QUALITY, "requirements.txt"),
      "--format",
      "json",
      "--progress-spinner",
      "off",
    ],
    cwd: QUALITY,
  },
};

const active = new Map();

let stopping = false;

function log(color, message) {
  writeOutput(`${COLORS[color]}${message}${COLORS.reset}`);
}

function elapsed(started) {
  const seconds = Math.floor((performance.now() - started) / 1000);

  return seconds >= 60 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${seconds}s`;
}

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

  for (const entry of active.values()) {
    signalChild(entry.child, "SIGTERM");

    setTimeout(() => {
      if (active.has(entry.id)) {
        signalChild(entry.child, "SIGKILL");
      }
    }, 5_000).unref();
  }
}

process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);

function classify(id, report, code) {
  let findings;

  switch (id) {
    case "npm":
      if (report.error || !Number.isInteger(report.metadata?.vulnerabilities?.total)) {
        throw new Error("Invalid npm audit report.");
      }

      findings = report.metadata.vulnerabilities.total;
      break;

    case "rust": {
      const vulnerabilities = report.vulnerabilities?.list;

      if (!Array.isArray(vulnerabilities)) {
        throw new Error("Invalid Cargo Audit report.");
      }

      const warnings = Object.values(report.warnings ?? {}).flat();

      findings = vulnerabilities.length + warnings.length;

      break;
    }

    case "python": {
      const dependencies = Array.isArray(report) ? report : report.dependencies;

      if (!Array.isArray(dependencies)) {
        throw new Error("Invalid Python Audit report.");
      }

      const skipped = dependencies.filter(
        (dependency) => dependency.skip_reason || !Array.isArray(dependency.vulns),
      );

      if (skipped.length > 0) {
        throw new Error(`${skipped.length} Python dependencies could not be audited.`);
      }

      findings = dependencies.reduce((total, dependency) => total + dependency.vulns.length, 0);

      break;
    }

    default:
      throw new Error(`Unknown audit: ${id}`);
  }

  if (![0, 1].includes(code) || (code !== 0 && findings === 0)) {
    throw new Error(`Audit exited unexpectedly with code ${code}.`);
  }

  return {
    status: findings > 0 ? "findings" : "clean",
    findings,
  };
}

function runTool(audit, tool) {
  return new Promise((_resolve) => {
    const started = performance.now();

    let stdout = "";
    let stderr = "";
    let failure;
    let timedOut = false;
    let killTimer;

    const child = spawn(tool.command, tool.args, {
      cwd: tool.cwd,
      env: process.env,
      detached: process.platform !== "win32",
      stdio: ["ignore", "pipe", "pipe"],
    });

    active.set(audit.id, {
      id: audit.id,
      name: audit.name,
      child,
      started,
    });

    log("blue", `● ${audit.name} started.`);

    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");

    child.stdout.on("data", (chunk) => {
      stdout += chunk;
    });

    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });

    const timeout = setTimeout(() => {
      timedOut = true;

      signalChild(child, "SIGTERM");

      killTimer = setTimeout(() => {
        signalChild(child, "SIGKILL");
      }, 5_000);
    }, config.auditTimeoutMs);

    child.once("error", (error) => {
      failure = error;
    });

    child.once("close", (code) => {
      clearTimeout(timeout);
      clearTimeout(killTimer);

      active.delete(audit.id);

      _resolve({
        code,
        stdout,
        stderr,
        failure,
        timedOut,
        duration: elapsed(started),
      });
    });
  });
}

async function auditDependency(audit) {
  const tool = TOOLS[audit.id];

  try {
    const version = execFileSync(tool.command, tool.versionArgs, {
      cwd: tool.cwd,
      encoding: "utf8",
      timeout: 15_000,
    }).trim();

    const current = fingerprint(audit, version);

    if (!FORCE) {
      const cached = readCache(audit.id, current);

      if (cached) {
        log(
          cached.status === "clean" ? "green" : "yellow",
          `✓ ${audit.name}: cached result ` + `(${cached.findings} findings).`,
        );

        return {
          ...cached,
          name: audit.name,
          cached: true,
        };
      }
    }

    invalidateCache(audit.id);

    const output = await runTool(audit, tool);

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Write local security diagnostics.
    writeFileSync(resolve(LOGS, `${audit.id}.log`), output.stderr, { mode: 0o600 });

    if (stopping || output.timedOut || output.failure) {
      throw new Error(
        output.failure?.message ?? (output.timedOut ? "Audit timed out." : "Audit interrupted."),
      );
    }

    const report = JSON.parse(output.stdout);

    const result = classify(audit.id, report, output.code);

    if (fingerprint(audit, version) !== current) {
      throw new Error("Dependency manifests changed during audit.");
    }

    const state = saveResult(audit.id, current, report, result);

    log(
      result.status === "clean" ? "green" : "yellow",
      `${result.status === "clean" ? "✓" : "!"} ` +
        `${audit.name}: ${result.findings} findings ` +
        `(${output.duration}).`,
    );

    return {
      ...state,
      name: audit.name,
      cached: false,
    };
  } catch (error) {
    invalidateCache(audit.id);

    log("red", `✗ ${audit.name}: ${error.message}`);

    return {
      name: audit.name,
      status: "error",
      findings: null,
    };
  }
}

async function main() {
  initializeCache();

  log("blue", "SECURITY · DEPENDENCY ANALYSIS");
  log("gray", "─".repeat(55));
  log("gray", `Parallel audits: ${config.audits.length}`);

  const heartbeat = setInterval(() => {
    for (const entry of active.values()) {
      log("blue", `● ${entry.name} still running (${elapsed(entry.started)}).`);
    }
  }, config.heartbeatMs);

  heartbeat.unref();

  try {
    const results = await Promise.all(config.audits.map(auditDependency));

    writeOutput();
    log("blue", "SECURITY SUMMARY");
    log("gray", "─".repeat(55));

    for (const result of results) {
      const status = result.status === "error" ? "ERROR" : `${result.findings} findings`;

      log(
        result.status === "clean" ? "green" : result.status === "error" ? "red" : "yellow",
        `${result.name.padEnd(20)} ${status}` + `${result.cached ? " (Cached)" : ""}`,
      );
    }

    log("gray", "─".repeat(55));

    if (stopping) {
      process.exitCode = 130;
    } else if (results.some((result) => result.status === "error")) {
      process.exitCode = 2;
    } else if (results.some((result) => result.status === "findings")) {
      process.exitCode = 1;
    }

    log("gray", "Security results do not block development.");
  } finally {
    clearInterval(heartbeat);
  }
}

let release;

try {
  release = await acquireAnalysisLock({
    isStopping: () => stopping,
  });

  if (release && !stopping) {
    await main();
  }
} catch (error) {
  log("red", error.message);

  process.exitCode = stopping ? 130 : 2;
} finally {
  if (release) {
    await release();
  }
}
