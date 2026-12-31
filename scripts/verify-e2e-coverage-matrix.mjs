#!/usr/bin/env node
/**
 * Validates the versioned functional E2E coverage matrix and prints a concise report.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const matrixPath = path.join(repoRoot, "apps/web/tests/e2e/coverage-matrix.json");

const matrix = JSON.parse(fs.readFileSync(matrixPath, "utf8"));
const entries = Array.isArray(matrix.entries) ? matrix.entries : [];

const knownFiles = new Set();
const scanRoots = [
  ["apps/web/tests/e2e", path.join(repoRoot, "apps/web/tests/e2e")],
  ["apps/server-rust/tests", path.join(repoRoot, "apps/server-rust/tests")],
  ["scripts/tests", path.join(repoRoot, "scripts/tests")],
];

for (const [prefix, dir] of scanRoots) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- dir is one of three static repository test directories above
  for (const rel of fs.readdirSync(dir, { recursive: true })) {
    knownFiles.add(`${prefix}/${String(rel).replaceAll("\\", "/")}`);
  }
}

const seenIds = new Set();
const missingFiles = [];
const counts = {
  total: entries.length,
  real: 0,
  mocked: 0,
  optInReal: 0,
  verified: 0,
  pendingExternal: 0,
};

for (const entry of entries) {
  if (seenIds.has(entry.id)) {
    console.error(`Duplicate matrix entry ID: ${entry.id}`);
    process.exit(1);
  }

  seenIds.add(entry.id);

  if (!knownFiles.has(entry.testFile)) {
    missingFiles.push(`${entry.id}: ${entry.testFile}`);
  }

  if (entry.coverageMode === "real") counts.real++;
  else if (entry.coverageMode === "mocked") counts.mocked++;
  else if (entry.coverageMode === "opt_in_real") counts.optInReal++;

  if (entry.status === "verified") counts.verified++;
  else counts.pendingExternal++;
}

if (missingFiles.length > 0) {
  console.error(
    `Missing test files referenced in coverage matrix:\n  - ${missingFiles.join("\n  - ")}`,
  );
  process.exit(1);
}

process.stdout.write(
  `Functional Coverage Matrix OK: total=${counts.total} real=${counts.real} mocked=${counts.mocked} opt_in_real=${counts.optInReal} verified=${counts.verified} pending_external=${counts.pendingExternal}\n`,
);
