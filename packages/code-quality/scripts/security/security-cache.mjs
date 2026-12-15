import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { realPathInside, resolveInside, validateIdentifier } from "../shared/safe-path.mjs";

export const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));

export const QUALITY = resolve(ROOT, "packages/code-quality");

export const SECURITY = resolve(QUALITY, ".cache/security");

export const REPORTS = resolve(SECURITY, "reports");
export const LOGS = resolve(SECURITY, "logs");

const FINGERPRINTS = resolve(SECURITY, "fingerprints");

function sha256(content) {
  return createHash("sha256").update(content).digest("hex");
}

export function initializeCache() {
  for (const directory of [REPORTS, LOGS, FINGERPRINTS]) {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Create internal security directories.
    mkdirSync(directory, {
      recursive: true,
      mode: 0o700,
    });
  }
}

function statePath(id) {
  return resolve(FINGERPRINTS, `${validateIdentifier(id)}.json`);
}

export function reportPath(id) {
  return resolve(REPORTS, `${validateIdentifier(id)}.json`);
}

export function fingerprint(audit, version) {
  const hash = createHash("sha256");

  hash.update(
    JSON.stringify({
      schema: 1,
      audit,
      version,
      platform: process.platform,
      architecture: process.arch,
    }),
  );

  const paths = new Set([
    ...audit.manifests,
    "packages/code-quality/security.json",
    "packages/code-quality/scripts/security/security.mjs",
    "packages/code-quality/scripts/security/security-cache.mjs",
  ]);

  if (audit.id === "npm" || audit.id === "rust") {
    const files = execFileSync(
      "git",
      ["ls-files", "--cached", "--others", "--exclude-standard", "-z"],
      {
        cwd: ROOT,
        encoding: "utf8",
        maxBuffer: 32 * 1024 * 1024,
      },
    );

    for (const path of files.split("\0")) {
      if (audit.id === "npm" && /(^|\/)(package\.json|package-lock\.json)$/.test(path)) {
        paths.add(path);
      }

      if (audit.id === "rust" && /(^|\/)(Cargo\.toml|Cargo\.lock)$/.test(path)) {
        paths.add(path);
      }
    }
  }

  for (const path of [...paths].sort()) {
    hash.update(JSON.stringify(path));

    try {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read dependency fingerprint inputs.
      hash.update(sha256(readFileSync(realPathInside(ROOT, resolveInside(ROOT, path)))));
    } catch (error) {
      if (error.code !== "ENOENT") throw error;

      hash.update("MISSING");
    }
  }

  return hash.digest("hex");
}

export function invalidateCache(id) {
  rmSync(statePath(id), { force: true });
}

export function readCache(id, current) {
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read internal security cache state.
    const state = JSON.parse(readFileSync(realPathInside(FINGERPRINTS, statePath(id)), "utf8"));

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read generated security reports.
    const report = readFileSync(realPathInside(REPORTS, reportPath(id)));

    if (
      state.fingerprint !== current ||
      state.reportHash !== sha256(report) ||
      !["clean", "findings"].includes(state.status)
    ) {
      return null;
    }

    return state;
  } catch {
    return null;
  }
}

function atomicWrite(path, content) {
  const temporary = `${path}.${randomUUID()}.tmp`;

  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Write exclusive temporary security files.
    writeFileSync(temporary, content, {
      flag: "wx",
      mode: 0o600,
    });

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Atomically publish security results.
    renameSync(temporary, path);
  } finally {
    rmSync(temporary, { force: true });
  }
}

export function saveResult(id, current, report, result) {
  const content = JSON.stringify(report, null, 2) + "\n";

  atomicWrite(reportPath(id), content);

  const state = {
    fingerprint: current,
    reportHash: sha256(content),
    status: result.status,
    findings: result.findings,
    generatedAt: new Date().toISOString(),
  };

  atomicWrite(statePath(id), JSON.stringify(state, null, 2) + "\n");

  return state;
}
