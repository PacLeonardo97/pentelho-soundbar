import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readlinkSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { realPathInside, resolveInside, validateIdentifier } from "./safe-path.mjs";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));

const QUALITY = resolve(ROOT, "packages/code-quality");
const CACHE = resolve(QUALITY, ".cache/fingerprints");
const REPORTS = resolve(QUALITY, ".cache/reports");

const SCHEMA_VERSION = 1;

const GLOBAL_FILES = new Set([
  "Makefile",
  "mise.toml",
  "package.json",
  "package-lock.json",
  "turbo.json",
  "tsconfig.json",
  "tsconfig.eslint.json",
  "docker-compose.yml",
]);

const IGNORED = new Set([
  ".git",
  ".cache",
  ".turbo",
  ".venv",
  ".scannerwork",
  "node_modules",
  "target",
  "dist",
  "coverage",
  "__pycache__",
  "data",
]);

function relevant(step, path) {
  if (path.split("/").some((part) => IGNORED.has(part)) || /(^|\/)\.env($|\.)/.test(path)) {
    return false;
  }

  if (
    GLOBAL_FILES.has(path) ||
    path.startsWith("packages/code-quality/") ||
    path.startsWith("scripts/") ||
    path.startsWith(".github/") ||
    /(^|\/)(package-lock\.json|Cargo\.lock|Cargo\.toml)$/.test(path) ||
    /(^|\/)(rust-toolchain\.toml|package\.json)$/.test(path)
  ) {
    return true;
  }

  switch (step) {
    case "analyze:cpp":
      return path.startsWith("apps/server-rust/native/");

    case "coverage:frontend":
      return (
        path.startsWith("apps/web/") ||
        path.startsWith("packages/shared/") ||
        path.startsWith("packages/code-style/")
      );

    case "coverage:rust":
      return path.startsWith("apps/server-rust/") || path.startsWith("packages/shared/");

    case "coverage:python":
      return path.endsWith(".py") || /requirements.*\.txt$/.test(path);

    default:
      return true;
  }
}

function files() {
  const output = execFileSync(
    "git",
    ["ls-files", "--cached", "--others", "--exclude-standard", "-z"],
    {
      cwd: ROOT,
      encoding: "utf8",
      maxBuffer: 32 * 1024 * 1024,
    },
  );

  return [...new Set(output.split("\0").filter(Boolean))].sort();
}

function hashFile(path) {
  return (
    createHash("sha256")
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read internal analysis inputs.
      .update(readFileSync(realPathInside(ROOT, path)))
      .digest("hex")
  );
}

function fingerprint(step) {
  const hash = createHash("sha256");

  hash.update(
    JSON.stringify({
      schema: SCHEMA_VERSION,
      step,
      platform: process.platform,
      architecture: process.arch,
      node: process.version,
    }),
  );

  for (const path of files()) {
    if (!relevant(step, path)) continue;

    const absolute = resolveInside(ROOT, path);

    hash.update(JSON.stringify(path));

    try {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Inspect repository input metadata.
      const stat = lstatSync(absolute);

      if (stat.isSymbolicLink()) {
        // eslint-disable-next-line security/detect-non-literal-fs-filename -- Inspect symbolic link metadata.
        hash.update(readlinkSync(absolute));

        // eslint-disable-next-line security/detect-non-literal-fs-filename -- Check repository input availability.
        if (existsSync(absolute)) {
          hash.update(hashFile(absolute));
        }
      } else if (stat.isFile()) {
        hash.update(hashFile(absolute));
      } else {
        throw new Error(`Unsupported fingerprint input: ${path}`);
      }
    } catch (error) {
      if (error.code === "ENOENT") {
        hash.update("DELETED");
      } else {
        throw error;
      }
    }
  }

  return hash.digest("hex");
}

function statePath(step) {
  return resolve(CACHE, `${validateIdentifier(step).replaceAll(":", "-")}.json`);
}

export function getFingerprint(step) {
  return fingerprint(step);
}

export function invalidateCache(step) {
  rmSync(statePath(step), { force: true });
}

export function readCache(step, report, current) {
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read internal cache state.
    const state = JSON.parse(readFileSync(realPathInside(CACHE, statePath(step)), "utf8"));

    const reportPath = resolveInside(REPORTS, report);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Inspect generated report metadata.
    const stat = lstatSync(reportPath);

    return (
      stat.isFile() &&
      stat.size > 0 &&
      state.schema === SCHEMA_VERSION &&
      state.fingerprint === current &&
      state.reportHash === hashFile(reportPath)
    );
  } catch {
    return false;
  }
}

export function saveCache(step, report, before) {
  const after = fingerprint(step);

  if (before !== after) {
    invalidateCache(step);

    return false;
  }

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Create the internal cache directory.
  mkdirSync(CACHE, { recursive: true });

  const destination = statePath(step);
  const temporary = `${destination}.${randomUUID()}.tmp`;

  const state = {
    schema: SCHEMA_VERSION,
    fingerprint: after,
    reportHash: hashFile(resolveInside(REPORTS, report)),
    generatedAt: new Date().toISOString(),
  };

  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Write exclusive temporary cache state.
    writeFileSync(temporary, JSON.stringify(state, null, 2) + "\n", {
      flag: "wx",
      mode: 0o600,
    });
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Atomically publish cache state.
    renameSync(temporary, destination);
  } finally {
    rmSync(temporary, { force: true });
  }

  return true;
}
