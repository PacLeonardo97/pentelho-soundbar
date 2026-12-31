#!/usr/bin/env node
/**
 * Strictly validates the versioned functional E2E coverage matrix against actual test files
 * and declared test cases, catching missing files, stale testCase references, and inconsistent states.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const matrixPath = path.join(repoRoot, "apps/web/tests/e2e/coverage-matrix.json");

const VALID_COVERAGE_MODES = new Set(["real", "mocked", "opt_in_real", "none"]);
const VALID_IMPL_STATUSES = new Set(["implemented", "partial", "pending"]);
const VALID_EXEC_STATUSES = new Set([
  "passed_local",
  "skipped_missing_dep",
  "pending_external",
  "not_implemented",
]);
const VALID_VALIDATION_TYPES = new Set([
  "e2e_browser",
  "api_integration",
  "rust_integration",
  "rust_contract",
  "python_policy",
  "soak",
  "uncovered",
]);

const matrix = JSON.parse(fs.readFileSync(matrixPath, "utf8"));
const entries = Array.isArray(matrix.entries) ? matrix.entries : [];

const knownFiles = new Map();
const scanRoots = [
  ["apps/web/tests/e2e", path.join(repoRoot, "apps/web/tests/e2e")],
  ["apps/server-rust/tests", path.join(repoRoot, "apps/server-rust/tests")],
  ["scripts/tests", path.join(repoRoot, "scripts/tests")],
];

for (const [prefix, dir] of scanRoots) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- static repository test directories
  for (const rel of fs.readdirSync(dir, { recursive: true })) {
    const relNorm = String(rel).replaceAll("\\", "/");
    const full = path.join(dir, relNorm);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- path enumerated from static test directory
    if (fs.statSync(full).isFile()) {
      knownFiles.set(`${prefix}/${relNorm}`, full);
    }
  }
}

const fileContentCache = new Map();
const seenIds = new Set();
const errors = [];
const counts = {
  total: entries.length,
  real: 0,
  mocked: 0,
  optInReal: 0,
  none: 0,
  implemented: 0,
  partial: 0,
  pending: 0,
  passedLocal: 0,
  skippedMissingDep: 0,
  pendingExternal: 0,
  notImplemented: 0,
  byType: {
    e2e_browser: 0,
    api_integration: 0,
    rust_integration: 0,
    rust_contract: 0,
    python_policy: 0,
    soak: 0,
    uncovered: 0,
  },
};

for (const entry of entries) {
  const id = entry.id ?? "<missing-id>";
  if (seenIds.has(id)) {
    errors.push(`Duplicate matrix entry ID: ${id}`);
    continue;
  }

  seenIds.add(id);

  if (!VALID_COVERAGE_MODES.has(entry.coverageMode)) {
    errors.push(`${id}: invalid coverageMode '${entry.coverageMode}'`);
  }

  if (!VALID_IMPL_STATUSES.has(entry.implementationStatus)) {
    errors.push(`${id}: invalid implementationStatus '${entry.implementationStatus}'`);
  }

  if (!VALID_EXEC_STATUSES.has(entry.executionStatus)) {
    errors.push(`${id}: invalid executionStatus '${entry.executionStatus}'`);
  }

  if (!VALID_VALIDATION_TYPES.has(entry.validationType)) {
    errors.push(`${id}: invalid validationType '${entry.validationType}'`);
  }

  if (entry.implementationStatus === "pending") {
    if (entry.executionStatus === "passed_local") {
      errors.push(`${id}: pending implementation cannot have executionStatus='passed_local'`);
    }

    if (!entry.notExecutedReason) {
      errors.push(`${id}: pending entry must document notExecutedReason`);
    }
  } else {
    if (!entry.testFile || !knownFiles.has(entry.testFile)) {
      errors.push(`${id}: testFile not found: ${entry.testFile}`);
    } else if (!entry.testCase) {
      errors.push(`${id}: implemented/partial entry must specify testCase`);
    } else {
      const fullPath = knownFiles.get(entry.testFile);
      let content = fileContentCache.get(fullPath);
      if (content === undefined) {
        // eslint-disable-next-line security/detect-non-literal-fs-filename -- verified against static knownFiles map
        content = fs.readFileSync(fullPath, "utf8");
        fileContentCache.set(fullPath, content);
      }

      if (!content.includes(entry.testCase)) {
        errors.push(`${id}: testCase '${entry.testCase}' not found in ${entry.testFile}`);
      }
    }

    if (entry.executionStatus !== "passed_local" && !entry.notExecutedReason) {
      errors.push(`${id}: non-passed entry (${entry.executionStatus}) must document reason`);
    }
  }

  if (entry.coverageMode === "real") counts.real++;
  else if (entry.coverageMode === "mocked") counts.mocked++;
  else if (entry.coverageMode === "opt_in_real") counts.optInReal++;
  else if (entry.coverageMode === "none") counts.none++;

  if (entry.implementationStatus === "implemented") counts.implemented++;
  else if (entry.implementationStatus === "partial") counts.partial++;
  else if (entry.implementationStatus === "pending") counts.pending++;

  if (entry.executionStatus === "passed_local") counts.passedLocal++;
  else if (entry.executionStatus === "skipped_missing_dep") counts.skippedMissingDep++;
  else if (entry.executionStatus === "pending_external") counts.pendingExternal++;
  else if (entry.executionStatus === "not_implemented") counts.notImplemented++;

  if (VALID_VALIDATION_TYPES.has(entry.validationType)) {
    counts.byType[entry.validationType]++;
  }
}

if (errors.length > 0) {
  console.error(`Coverage matrix validation failed:\n  - ${errors.join("\n  - ")}`);
  process.exit(1);
}

process.stdout.write(
  `Functional Coverage Matrix OK: total=${counts.total} ` +
    `(type: e2e_browser=${counts.byType.e2e_browser}, rust_integration=${counts.byType.rust_integration}, rust_contract=${counts.byType.rust_contract}, python_policy=${counts.byType.python_policy}, soak=${counts.byType.soak}, uncovered=${counts.byType.uncovered}) ` +
    `(mode: real=${counts.real}, mocked=${counts.mocked}, opt_in_real=${counts.optInReal}, none=${counts.none}) ` +
    `(impl: implemented=${counts.implemented}, partial=${counts.partial}, pending=${counts.pending}) ` +
    `(exec: passed_local=${counts.passedLocal}, skipped_missing_dep=${counts.skippedMissingDep}, pending_external=${counts.pendingExternal}, not_implemented=${counts.notImplemented})\n`,
);
