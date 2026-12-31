#!/usr/bin/env node
/**
 * Local Rust build artifact & storage manager for Pentelho Soundbar.
 *
 * Portable across macOS and Linux (Node.js built-ins only).
 * - Reports logical vs allocated disk usage (deduplicating hardlinks by dev/ino)
 *   and filesystem available space.
 * - Evaluates configurable Rust-artifact-only storage alerts (default: 25 GB warn, 50 GB critical)
 *   without blocking development or performing automatic deletion.
 * - Performs selective cleanup using Cargo-supported mechanisms (`cargo clean --profile`,
 *   `cargo clean --doc`, `cargo clean --target-dir`) while strictly preserving `voice-native`,
 *   `data/` (DB, models, sounds, videos), `.env`, credentials, and global caches.
 * - Protects against symlinks, out-of-repo paths, shared external target dirs, and active builds.
 * - Invalidates `.cache/e2e-backend-manifest.json` whenever the referenced binary is removed.
 */
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_REPO_ROOT = path.resolve(__dirname, "..");

const GIB = 1024 * 1024 * 1024;
const MIB = 1024 * 1024;
const KIB = 1024;

const DEFAULT_WARN_GB = 25;
const DEFAULT_CRITICAL_GB = 50;

const VALID_SCOPES = new Set(["all", "debug", "release", "coverage", "doc"]);

/** Formats byte counts into human-readable IEC units. */
export function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  if (bytes >= GIB) return `${(bytes / GIB).toFixed(2)} GiB`;
  if (bytes >= MIB) return `${(bytes / MIB).toFixed(1)} MiB`;
  if (bytes >= KIB) return `${(bytes / KIB).toFixed(1)} KiB`;

  return `${Math.round(bytes)} B`;
}

/** Parses a positive numeric threshold (GB) from CLI or env. */
function parseThresholdGb(raw, fallback, name) {
  if (raw === undefined || raw === null || raw === "") return fallback;

  const parsed = Number(raw);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    throw new Error(`Invalid ${name}: expected a positive number of GB, got '${raw}'`);
  }

  return parsed;
}

/**
 * Validates that `candidatePath` resides strictly within `realRepoRoot`
 * and that no path component between `realRepoRoot` and `candidatePath`
 * (inclusive) is a symbolic link.
 */
export function assertSafeRepoSubpath(repoRoot, candidatePath, label = "path") {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- repo root validated by caller
  const realRoot = fs.realpathSync(repoRoot);
  const resolved = path.resolve(realRoot, candidatePath);
  const rel = path.relative(realRoot, resolved);

  if (!rel || rel === "." || rel.startsWith("..") || path.isAbsolute(rel)) {
    throw new Error(
      `Refusing unsafe ${label} outside repository root (${realRoot}): ${candidatePath}`,
    );
  }

  const parts = rel.split(path.sep);
  let cursor = realRoot;

  for (const part of parts) {
    cursor = path.join(cursor, part);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated segment under realRoot
    if (!fs.existsSync(cursor)) {
      // Also check lstat in case of a dangling symlink at this segment.
      try {
        // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated segment under realRoot
        const lst = fs.lstatSync(cursor);
        if (lst.isSymbolicLink()) {
          throw new Error(`Refusing symlink in ${label}: ${cursor}`);
        }
      } catch (err) {
        if (err && err.code !== "ENOENT") throw err;
      }

      break;
    }

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated segment under realRoot
    const stat = fs.lstatSync(cursor);
    if (stat.isSymbolicLink()) {
      throw new Error(`Refusing symlink in ${label}: ${cursor}`);
    }
  }

  return resolved;
}

function safeLstat(targetPath, result) {
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- controlled tree walk
    return fs.lstatSync(targetPath);
  } catch (err) {
    if (err && (err.code === "EACCES" || err.code === "EPERM")) {
      result.permissionErrors += 1;

      return null;
    }

    if (err && err.code === "ENOENT") return null;
    throw err;
  }
}

function recordFileStats(st, seenInodes, result) {
  result.fileCount += 1;
  result.logicalBytes += st.size;

  const inodeKey = `${st.dev}:${st.ino}`;
  if (seenInodes.has(inodeKey)) {
    result.hardlinkedDuplicates += 1;

    return;
  }

  seenInodes.add(inodeKey);

  const blocksBytes = typeof st.blocks === "number" ? st.blocks * 512 : st.size;
  result.allocatedBytes += blocksBytes > 0 || st.size === 0 ? blocksBytes : st.size;
}

function pushDirEntries(dirPath, stack, result) {
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- controlled tree walk
    for (const name of fs.readdirSync(dirPath)) {
      stack.push(path.join(dirPath, name));
    }
  } catch (err) {
    if (err && (err.code === "EACCES" || err.code === "EPERM")) {
      result.permissionErrors += 1;

      return;
    }

    if (err && err.code === "ENOENT") return;
    throw err;
  }
}

/**
 * Computes both logical size and allocated disk usage (deduplicating hardlinks by dev/ino).
 * Never follows symbolic links.
 */
export function measurePathUsage(targetPath) {
  const result = {
    exists: false,
    isSymlink: false,
    logicalBytes: 0,
    allocatedBytes: 0,
    fileCount: 0,
    hardlinkedDuplicates: 0,
    symlinkCount: 0,
    permissionErrors: 0,
  };

  const rootStat = safeLstat(targetPath, result);
  if (!rootStat) {
    if (result.permissionErrors > 0) result.exists = true;

    return result;
  }

  result.exists = true;
  if (rootStat.isSymbolicLink()) {
    result.isSymlink = true;
    result.symlinkCount = 1;

    return result;
  }

  const seenInodes = new Set();
  const stack = [targetPath];

  while (stack.length > 0) {
    const current = stack.pop();
    const st = safeLstat(current, result);
    if (!st) continue;
    if (st.isSymbolicLink()) {
      result.symlinkCount += 1;
    } else if (st.isDirectory()) {
      pushDirEntries(current, stack, result);
    } else if (st.isFile()) {
      recordFileStats(st, seenInodes, result);
    }
  }

  return result;
}

/** Reads available and total space on the filesystem hosting `dirPath`. */
function getFilesystemSpace(dirPath) {
  try {
    const stat = fs.statfsSync(dirPath);
    const blockSize = Number(stat.bsize);
    const totalBytes = Number(stat.blocks) * blockSize;
    const availableBytes = Number(stat.bavail) * blockSize;

    return {
      totalBytes,
      availableBytes,
      usedBytes: Math.max(0, totalBytes - availableBytes),
    };
  } catch {
    return null;
  }
}

/**
 * Checks whether an advisory flock is currently held on `lockFilePath`
 * (e.g. Cargo's `.cargo-lock` file inside a target directory).
 * Returns true if locked by another process, false otherwise.
 */
function isFlockHeld(lockFilePath) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- lock file inside validated target dir
  if (!fs.existsSync(lockFilePath)) return false;

  const probe = spawnSync(
    "python3",
    [
      "-B",
      "-c",
      [
        "import fcntl, os, sys",
        "fd = os.open(sys.argv[1], os.O_RDONLY)",
        "try:",
        "    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)",
        "    fcntl.flock(fd, fcntl.LOCK_UN)",
        "    sys.exit(0)",
        "except BlockingIOError:",
        "    sys.exit(42)",
        "finally:",
        "    os.close(fd)",
      ].join("\n"),
      lockFilePath,
    ],
    { encoding: "utf8" },
  );

  return probe.status === 42;
}

/**
 * Detects active Rust builds/tests/coverage targeting this repository via:
 * 1. Advisory flock on Cargo `.cargo-lock` files in target/coverage dirs.
 * 2. Running `cargo`/`rustc`/`cargo-llvm-cov` processes referencing `realRepoRoot`.
 */
export function detectActiveBuilds(repoRoot, lockPaths) {
  const activeReasons = [];

  for (const lockPath of lockPaths) {
    if (isFlockHeld(lockPath)) {
      activeReasons.push(`active Cargo lock held on ${path.relative(repoRoot, lockPath)}`);
    }
  }

  if (process.env.STORAGE_SKIP_PROCESS_SCAN !== "1") {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- repo root validated by caller
    const realRoot = fs.realpathSync(repoRoot);
    const ps = spawnSync("ps", ["-eo", "pid=,ppid=,command="], { encoding: "utf8" });
    if (ps.status === 0 && ps.stdout) {
      const selfPids = new Set([process.pid, process.ppid]);
      const buildBinRe = /(?:^|\/)(?:cargo|rustc|cargo-llvm-cov|clippy-driver)(?:\s|$)/;

      for (const line of ps.stdout.split("\n")) {
        const trimmed = line.trim();
        if (!trimmed) continue;

        const match = /^(\d+)\s+(\d+)\s+(.*)$/.exec(trimmed);
        if (!match) continue;

        const pid = Number(match[1]);
        const cmd = match[3];
        if (selfPids.has(pid)) continue;
        if (!buildBinRe.test(cmd)) continue;
        if (cmd.includes(realRoot) || cmd.includes(repoRoot)) {
          activeReasons.push(`active build process pid=${pid}: ${cmd.slice(0, 120)}`);
        }
      }
    }
  }

  return activeReasons;
}

/** Resolves all categorized repository paths and checks for external target overrides. */
function buildLayout(repoRoot) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- repo root validated by caller
  const realRoot = fs.realpathSync(repoRoot);
  const serverDir = path.join(realRoot, "apps/server-rust");
  const defaultTargetDir = path.join(serverDir, "target");
  const defaultCoverageDir = path.join(realRoot, "packages/code-quality/.cache/rust-target");
  const legacyCoverageDir = path.join(defaultTargetDir, "llvm-cov-target");
  const lcovReportPath = path.join(realRoot, "packages/code-quality/.cache/reports/rust.lcov");
  const e2eManifestPath = path.join(realRoot, ".cache/e2e-backend-manifest.json");

  const warnings = [];
  const externalOverrides = [];

  for (const envName of ["CARGO_TARGET_DIR", "CARGO_LLVM_COV_TARGET_DIR"]) {
    const val = process.env[envName];
    if (!val) continue;

    const resolved = path.resolve(realRoot, val);
    const rel = path.relative(realRoot, resolved);
    if (!rel || rel.startsWith("..") || path.isAbsolute(rel)) {
      externalOverrides.push({ envName, path: resolved });
      warnings.push(
        `${envName}=${resolved} points outside the repository; it is treated as shared/external and will never be deleted.`,
      );
    }
  }

  return {
    realRoot,
    serverDir,
    cargoManifest: path.join(serverDir, "Cargo.toml"),
    targetDir: defaultTargetDir,
    categories: {
      rustArtifacts: [
        {
          id: "debug",
          scope: "debug",
          label: "Rust debug/test artifacts",
          path: path.join(defaultTargetDir, "debug"),
          cleanMethod: "cargo-profile-dev",
        },
        {
          id: "release",
          scope: "release",
          label: "Rust release artifacts",
          path: path.join(defaultTargetDir, "release"),
          cleanMethod: "cargo-profile-release",
        },
        {
          id: "coverage",
          scope: "coverage",
          label: "Rust LLVM coverage target",
          path: defaultCoverageDir,
          cleanMethod: "cargo-target-dir",
        },
        {
          id: "coverage-legacy",
          scope: "coverage",
          label: "Rust LLVM coverage target (legacy)",
          path: legacyCoverageDir,
          cleanMethod: "cargo-target-dir",
        },
        {
          id: "coverage-lcov",
          scope: "coverage",
          label: "Rust LCOV coverage report",
          path: lcovReportPath,
          cleanMethod: "remove-file",
        },
        {
          id: "doc",
          scope: "doc",
          label: "Rust rustdoc artifacts",
          path: path.join(defaultTargetDir, "doc"),
          cleanMethod: "cargo-doc",
        },
        {
          id: "flycheck",
          scope: "debug",
          label: "Rust-analyzer flycheck cache",
          path: path.join(defaultTargetDir, "flycheck0"),
          cleanMethod: "remove-dir",
        },
      ],
      preserved: [
        {
          id: "voice-native",
          label: "Native voice runtime & downloads (preserved)",
          path: path.join(defaultTargetDir, "voice-native"),
        },
        {
          id: "models",
          label: "AI models (preserved)",
          path: path.join(serverDir, "data/models"),
        },
        {
          id: "database",
          label: "SQLite database (preserved)",
          path: path.join(serverDir, "data/database"),
        },
        {
          id: "media-data",
          label: "User sounds (preserved)",
          path: path.join(serverDir, "data/sounds"),
        },
        {
          id: "videos-data",
          label: "User videos (preserved)",
          path: path.join(serverDir, "data/videos"),
        },
        {
          id: "identity",
          label: "Bot identity & credentials (preserved)",
          path: path.join(serverDir, "data/identity"),
        },
      ],
    },
    lockPaths: [
      path.join(defaultTargetDir, ".cargo-lock"),
      path.join(defaultCoverageDir, ".cargo-lock"),
      path.join(legacyCoverageDir, ".cargo-lock"),
    ],
    e2eManifestPath,
    warnings,
    externalOverrides,
  };
}

/** Evaluates storage alert level for Rust build artifacts only. */
export function evaluateAlertLevel(rustAllocatedBytes, warnGb, criticalGb) {
  const warnBytes = warnGb * GIB;
  const criticalBytes = criticalGb * GIB;

  if (rustAllocatedBytes >= criticalBytes) {
    return {
      level: "critical",
      warnGb,
      criticalGb,
      message: `CRITICAL: Rust build artifacts (${formatBytes(rustAllocatedBytes)}) reached or exceeded ${criticalGb} GB threshold. Run 'npm run storage:clean:preview' to inspect reclaimable space.`,
    };
  }

  if (rustAllocatedBytes >= warnBytes) {
    return {
      level: "warning",
      warnGb,
      criticalGb,
      message: `WARNING: Rust build artifacts (${formatBytes(rustAllocatedBytes)}) reached or exceeded ${warnGb} GB threshold. Consider running 'npm run storage:clean:preview'.`,
    };
  }

  return {
    level: "ok",
    warnGb,
    criticalGb,
    message: `OK: Rust build artifacts (${formatBytes(rustAllocatedBytes)}) are below ${warnGb} GB warning threshold.`,
  };
}

/** Collects full storage report without modifying any files. */
export function collectStorageStatus(repoRoot, options = {}) {
  const warnGb = parseThresholdGb(
    options.warnGb ?? process.env.STORAGE_WARN_GB,
    DEFAULT_WARN_GB,
    "warnGb",
  );
  const criticalGb = parseThresholdGb(
    options.criticalGb ?? process.env.STORAGE_CRITICAL_GB,
    DEFAULT_CRITICAL_GB,
    "criticalGb",
  );

  if (criticalGb <= warnGb) {
    throw new Error(
      `Invalid alert thresholds: critical (${criticalGb} GB) must be greater than warning (${warnGb} GB)`,
    );
  }

  const layout = buildLayout(repoRoot);
  const rustEntries = layout.categories.rustArtifacts.map((entry) => ({
    ...entry,
    relativePath: path.relative(layout.realRoot, entry.path),
    usage: measurePathUsage(entry.path),
  }));
  const preservedEntries = layout.categories.preserved.map((entry) => ({
    ...entry,
    relativePath: path.relative(layout.realRoot, entry.path),
    usage: measurePathUsage(entry.path),
  }));

  const rustAllocatedBytes = rustEntries.reduce((sum, e) => sum + e.usage.allocatedBytes, 0);
  const rustLogicalBytes = rustEntries.reduce((sum, e) => sum + e.usage.logicalBytes, 0);
  const preservedAllocatedBytes = preservedEntries.reduce(
    (sum, e) => sum + e.usage.allocatedBytes,
    0,
  );
  const filesystem = getFilesystemSpace(layout.realRoot);
  const alert = evaluateAlertLevel(rustAllocatedBytes, warnGb, criticalGb);
  const activeBuilds = detectActiveBuilds(layout.realRoot, layout.lockPaths);

  return {
    repoRoot: layout.realRoot,
    platform: process.platform,
    arch: process.arch,
    filesystem,
    rustArtifacts: {
      allocatedBytes: rustAllocatedBytes,
      logicalBytes: rustLogicalBytes,
      entries: rustEntries,
    },
    preservedData: {
      allocatedBytes: preservedAllocatedBytes,
      entries: preservedEntries,
    },
    alert,
    activeBuilds,
    warnings: layout.warnings,
    e2eManifestPath: layout.e2eManifestPath,
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- repo-local manifest path
    e2eManifestExists: fs.existsSync(layout.e2eManifestPath),
  };
}

/** Checks if the E2E backend manifest references a binary that will be removed by `selectedEntries`. */
function willInvalidateE2eManifest(repoRoot, manifestPath, selectedEntries) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated repo-local manifest
  if (!fs.existsSync(manifestPath)) return { invalidate: false, reason: null };

  let manifest;
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated repo-local manifest
    manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  } catch {
    return { invalidate: true, reason: "manifest JSON is unreadable/corrupt" };
  }

  const binPath = typeof manifest?.binaryPath === "string" ? path.resolve(manifest.binaryPath) : "";
  const profile = typeof manifest?.profile === "string" ? manifest.profile : "";

  for (const entry of selectedEntries) {
    if (profile && entry.scope === profile) {
      return {
        invalidate: true,
        reason: `manifest references profile '${profile}' (${path.relative(repoRoot, binPath) || binPath})`,
      };
    }

    if (binPath) {
      const rel = path.relative(entry.path, binPath);
      if (rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel))) {
        return {
          invalidate: true,
          reason: `manifest binary resides under ${entry.relativePath}`,
        };
      }
    }
  }

  return { invalidate: false, reason: null };
}

/** Executes a single allowlisted cleanup action using Cargo-supported commands where applicable. */
function executeCleanEntry(repoRoot, cargoManifest, entry) {
  assertSafeRepoSubpath(repoRoot, entry.path, entry.id);

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated by assertSafeRepoSubpath
  if (!fs.existsSync(entry.path)) {
    return { removed: false, method: entry.cleanMethod };
  }

  const useCargo =
    process.env.STORAGE_NO_CARGO !== "1" &&
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- repo cargo manifest
    fs.existsSync(cargoManifest);

  const runCargoClean = (args) => {
    const toolchain = path.join(repoRoot, "scripts/toolchain.sh");
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- repo toolchain script
    const hasToolchain = fs.existsSync(toolchain);
    const cmd = hasToolchain ? "bash" : "cargo";
    const fullArgs = hasToolchain ? [toolchain, "exec", "rust", "cargo", ...args] : args;
    execFileSync(cmd, fullArgs, { cwd: repoRoot, stdio: "inherit" });
  };

  if (entry.cleanMethod === "cargo-profile-dev") {
    if (useCargo) {
      runCargoClean(["clean", "--profile", "dev", "--manifest-path", cargoManifest]);
    } else {
      fs.rmSync(entry.path, { recursive: true, force: true });
    }

    return { removed: true, method: useCargo ? "cargo clean --profile dev" : "fs.rmSync" };
  }

  if (entry.cleanMethod === "cargo-profile-release") {
    if (useCargo) {
      runCargoClean(["clean", "--profile", "release", "--manifest-path", cargoManifest]);
    } else {
      fs.rmSync(entry.path, { recursive: true, force: true });
    }

    return { removed: true, method: useCargo ? "cargo clean --profile release" : "fs.rmSync" };
  }

  if (entry.cleanMethod === "cargo-doc") {
    if (useCargo) {
      runCargoClean(["clean", "--doc", "--manifest-path", cargoManifest]);
    } else {
      fs.rmSync(entry.path, { recursive: true, force: true });
    }

    return { removed: true, method: useCargo ? "cargo clean --doc" : "fs.rmSync" };
  }

  if (entry.cleanMethod === "cargo-target-dir") {
    if (useCargo) {
      runCargoClean(["clean", "--target-dir", entry.path, "--manifest-path", cargoManifest]);
    } else {
      fs.rmSync(entry.path, { recursive: true, force: true });
    }

    return { removed: true, method: useCargo ? "cargo clean --target-dir" : "fs.rmSync" };
  }

  if (entry.cleanMethod === "remove-file" || entry.cleanMethod === "remove-dir") {
    fs.rmSync(entry.path, { recursive: entry.cleanMethod === "remove-dir", force: true });

    return { removed: true, method: entry.cleanMethod };
  }

  throw new Error(`Unsupported clean method '${entry.cleanMethod}' for ${entry.id}`);
}

/** Prompts interactively for explicit confirmation on TTY stdin. */
function promptConfirmation(question) {
  return new Promise((resolve) => {
    const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
    rl.question(question, (answer) => {
      rl.close();

      const normalized = answer.trim().toLowerCase();
      resolve(normalized === "yes" || normalized === "y");
    });
  });
}

function printStatusReport(report) {
  process.stdout.write("\n=== Pentelho Soundbar — Local Storage Status ===\n");
  process.stdout.write(`Repository: ${report.repoRoot} (${report.platform}/${report.arch})\n`);

  if (report.filesystem) {
    process.stdout.write(
      `Disk Space: ${formatBytes(report.filesystem.availableBytes)} available / ${formatBytes(report.filesystem.totalBytes)} total\n`,
    );
  }

  process.stdout.write("\n[Rust Build Artifacts (Cleanable)]\n");

  for (const entry of report.rustArtifacts.entries) {
    const status = entry.usage.exists
      ? `${formatBytes(entry.usage.allocatedBytes)} allocated (${formatBytes(entry.usage.logicalBytes)} logical, ${entry.usage.fileCount} files)`
      : "not present";
    process.stdout.write(`  - [${entry.scope}] ${entry.label}: ${status}\n`);
    process.stdout.write(`    path: ${entry.relativePath}\n`);
    if (entry.usage.isSymlink) {
      process.stdout.write("    WARNING: path is a symlink and will be refused by cleanup\n");
    }

    if (entry.usage.permissionErrors > 0) {
      process.stdout.write(
        `    WARNING: ${entry.usage.permissionErrors} permission error(s) encountered during scan\n`,
      );
    }
  }

  process.stdout.write(
    `  Total Rust artifacts: ${formatBytes(report.rustArtifacts.allocatedBytes)} allocated (${formatBytes(report.rustArtifacts.logicalBytes)} logical)\n`,
  );

  process.stdout.write("\n[Preserved Data & Native Dependencies (Never Deleted)]\n");

  for (const entry of report.preservedData.entries) {
    const status = entry.usage.exists
      ? `${formatBytes(entry.usage.allocatedBytes)} allocated`
      : "not present";
    process.stdout.write(`  - ${entry.label}: ${status} (${entry.relativePath})\n`);
  }

  process.stdout.write(`\n[Storage Alert] ${report.alert.message}\n`);
  process.stdout.write(
    `  Thresholds: warning=${report.alert.warnGb} GB, critical=${report.alert.criticalGb} GB (Rust artifacts only; non-blocking)\n`,
  );

  if (report.e2eManifestExists) {
    process.stdout.write(
      "  E2E precompiled manifest: present (.cache/e2e-backend-manifest.json)\n",
    );
  }

  if (report.activeBuilds.length > 0) {
    process.stdout.write("\n[Active Builds Detected]\n");

    for (const reason of report.activeBuilds) {
      process.stdout.write(`  - ${reason}\n`);
    }
  }

  for (const w of report.warnings) {
    process.stdout.write(`\nWARNING: ${w}\n`);
  }

  process.stdout.write("\n");
}

const VALUE_FLAGS = new Map([
  ["--scope", "scope"],
  ["--repo-root", "repoRoot"],
  ["--warn-gb", "warnGb"],
  ["--critical-gb", "criticalGb"],
]);

function parseCliArgs(argv) {
  const args = argv.slice(2);
  const hasSubcommand = Boolean(args[0] && !args[0].startsWith("-"));
  const opts = {
    command: hasSubcommand ? args[0] : "status",
    scope: "all",
    dryRun: false,
    yes: false,
    json: false,
    repoRoot: process.env.STORAGE_REPO_ROOT || DEFAULT_REPO_ROOT,
    warnGb: undefined,
    criticalGb: undefined,
  };

  for (let i = hasSubcommand ? 1 : 0; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === "--dry-run" || arg === "--preview") {
      opts.dryRun = true;
    } else if (arg === "--yes" || arg === "-y" || arg === "--confirm") {
      opts.yes = true;
    } else if (arg === "--json") {
      opts.json = true;
    } else if (VALUE_FLAGS.has(arg) && args[i + 1]) {
      opts[VALUE_FLAGS.get(arg)] = args[i + 1];
      i += 1;
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  if (!["status", "clean"].includes(opts.command)) {
    throw new Error(`Unknown command '${opts.command}'. Expected 'status' or 'clean'.`);
  }

  if (!VALID_SCOPES.has(opts.scope)) {
    throw new Error(
      `Invalid --scope '${opts.scope}'. Allowed values: ${[...VALID_SCOPES].join(", ")}`,
    );
  }

  return opts;
}

function outputDryRunPreview({
  opts,
  selected,
  reclaimableAllocated,
  reclaimableLogical,
  manifestCheck,
  report,
}) {
  const preview = {
    mode: "dry-run",
    scope: opts.scope,
    reclaimableAllocatedBytes: reclaimableAllocated,
    reclaimableLogicalBytes: reclaimableLogical,
    targets: selected.map((e) => ({
      id: e.id,
      path: e.relativePath,
      exists: e.usage.exists,
      allocatedBytes: e.usage.allocatedBytes,
      method: e.cleanMethod,
    })),
    willInvalidateE2eManifest: manifestCheck.invalidate,
    e2eManifestReason: manifestCheck.reason,
    activeBuilds: report.activeBuilds,
    preservedPaths: report.preservedData.entries.map((e) => e.relativePath),
  };

  if (opts.json) {
    process.stdout.write(`${JSON.stringify(preview, null, 2)}\n`);

    return;
  }

  process.stdout.write(`\n=== Storage Cleanup Preview (dry-run, scope=${opts.scope}) ===\n`);

  for (const e of selected) {
    const sz = e.usage.exists ? formatBytes(e.usage.allocatedBytes) : "not present";
    process.stdout.write(`  - ${e.label} (${e.relativePath}): ${sz} [${e.cleanMethod}]\n`);
  }

  process.stdout.write(
    `\nEstimated reclaimable space: ${formatBytes(reclaimableAllocated)} allocated (${formatBytes(reclaimableLogical)} logical)\n`,
  );
  if (manifestCheck.invalidate) {
    process.stdout.write(
      `E2E manifest: would invalidate .cache/e2e-backend-manifest.json (${manifestCheck.reason})\n`,
    );
  }

  process.stdout.write(
    "Preserved: voice-native runtime, data/ (SQLite, models, sounds, videos, identity), .env, and global caches.\n",
  );
  if (report.activeBuilds.length > 0) {
    process.stdout.write(
      `WARNING: Active build detected (${report.activeBuilds.join("; ")}). Actual cleanup would be blocked.\n`,
    );
  }

  process.stdout.write("Dry-run complete — no files were modified.\n\n");
}

async function confirmCleanupOrAbort(opts) {
  if (opts.yes) return true;
  if (!process.stdin.isTTY) {
    throw new Error(
      "Explicit confirmation is required for destructive cleanup. Re-run interactively or pass --yes.",
    );
  }

  const confirmed = await promptConfirmation('Type "yes" to proceed with deletion: ');
  if (!confirmed) {
    process.stdout.write("[storage] Cleanup cancelled by user.\n");
  }

  return confirmed;
}

async function runClean(opts) {
  const report = collectStorageStatus(opts.repoRoot, {
    warnGb: opts.warnGb,
    criticalGb: opts.criticalGb,
  });
  const layout = buildLayout(opts.repoRoot);
  const selected = report.rustArtifacts.entries.filter(
    (entry) => opts.scope === "all" || entry.scope === opts.scope,
  );

  for (const entry of selected) {
    assertSafeRepoSubpath(layout.realRoot, entry.path, entry.id);
  }

  const existingTargets = selected.filter((entry) => entry.usage.exists);
  const reclaimableAllocated = existingTargets.reduce((sum, e) => sum + e.usage.allocatedBytes, 0);
  const reclaimableLogical = existingTargets.reduce((sum, e) => sum + e.usage.logicalBytes, 0);
  const manifestCheck = willInvalidateE2eManifest(
    layout.realRoot,
    layout.e2eManifestPath,
    selected,
  );

  if (opts.dryRun) {
    outputDryRunPreview({
      opts,
      selected,
      reclaimableAllocated,
      reclaimableLogical,
      manifestCheck,
      report,
    });

    return;
  }

  if (report.activeBuilds.length > 0) {
    throw new Error(
      `Refusing to clean while an active build is running: ${report.activeBuilds.join("; ")}`,
    );
  }

  if (existingTargets.length === 0) {
    const emptyOut = opts.json
      ? `${JSON.stringify({ mode: "clean", scope: opts.scope, freedAllocatedBytes: 0, manifestInvalidated: false, results: [] }, null, 2)}\n`
      : `[storage] Nothing to clean for scope '${opts.scope}' (0 B reclaimable).\n`;
    process.stdout.write(emptyOut);

    return;
  }

  if (!opts.json) {
    process.stdout.write(`\n=== Storage Cleanup Plan (scope=${opts.scope}) ===\n`);

    for (const e of existingTargets) {
      process.stdout.write(
        `  - ${e.label} (${e.relativePath}): ${formatBytes(e.usage.allocatedBytes)}\n`,
      );
    }

    process.stdout.write(
      `Estimated reclaimable space: ${formatBytes(reclaimableAllocated)} allocated\n`,
    );
    if (manifestCheck.invalidate) {
      process.stdout.write(
        `Will invalidate .cache/e2e-backend-manifest.json (${manifestCheck.reason})\n`,
      );
    }
  }

  if (!(await confirmCleanupOrAbort(opts))) return;

  const results = existingTargets.map((entry) => ({
    id: entry.id,
    path: entry.relativePath,
    ...executeCleanEntry(layout.realRoot, layout.cargoManifest, entry),
  }));

  let manifestInvalidated = false;
  if (manifestCheck.invalidate) {
    assertSafeRepoSubpath(layout.realRoot, layout.e2eManifestPath, "e2eManifestPath");
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- validated by assertSafeRepoSubpath
    if (fs.existsSync(layout.e2eManifestPath)) {
      fs.rmSync(layout.e2eManifestPath, { force: true });
      manifestInvalidated = true;
      if (!opts.json) {
        process.stdout.write(
          `[storage] Invalidated E2E backend manifest (.cache/e2e-backend-manifest.json): ${manifestCheck.reason}\n`,
        );
      }
    }
  }

  const after = collectStorageStatus(opts.repoRoot, {
    warnGb: opts.warnGb,
    criticalGb: opts.criticalGb,
  });
  const freedBytes = Math.max(
    0,
    report.rustArtifacts.allocatedBytes - after.rustArtifacts.allocatedBytes,
  );

  if (opts.json) {
    process.stdout.write(
      `${JSON.stringify(
        {
          mode: "clean",
          scope: opts.scope,
          freedAllocatedBytes: freedBytes,
          manifestInvalidated,
          results,
        },
        null,
        2,
      )}\n`,
    );
  } else {
    process.stdout.write(
      `\n[storage] Cleanup finished (scope=${opts.scope}). Reclaimed ${formatBytes(freedBytes)} allocated.\n`,
    );
    process.stdout.write(`[storage] ${after.alert.message}\n\n`);
  }
}

async function main() {
  const opts = parseCliArgs(process.argv);
  if (opts.command === "status") {
    const report = collectStorageStatus(opts.repoRoot, {
      warnGb: opts.warnGb,
      criticalGb: opts.criticalGb,
    });
    if (opts.json) {
      process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
    } else {
      printStatusReport(report);
    }

    return;
  }

  await runClean(opts);
}

const isMainModule =
  process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isMainModule) {
  main().catch((err) => {
    process.stderr.write(`[storage] ERROR: ${err.message}\n`);
    process.exitCode = 1;
  });
}
