import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const REQUIRED_STRING_FIELDS = [
  "binaryPath",
  "gitSha",
  "sourceDigest",
  "platform",
  "arch",
  "profile",
  "sha256",
];
const VALID_FEATURE_RE = /^[A-Za-z0-9][A-Za-z0-9_/-]*$/;

/** Normalizes, validates, deduplicates, and sorts a Cargo feature list. */
export function normalizeFeatures(input, label = "features") {
  if (!Array.isArray(input) || input.length === 0) {
    throw new Error(`Invalid ${label}: expected a non-empty array of feature names`);
  }

  const normalized = new Set();

  for (const raw of input) {
    if (typeof raw !== "string") {
      throw new Error(`Invalid ${label}: every entry must be a string`);
    }

    const trimmed = raw.trim();
    if (!trimmed || !VALID_FEATURE_RE.test(trimmed)) {
      throw new Error(`Invalid Cargo feature name in ${label}: '${raw}'`);
    }

    normalized.add(trimmed);
  }

  return [...normalized].sort();
}

/**
 * Computes a deterministic SHA-256 digest of uncommitted changes under apps/server-rust
 * so local dirty working-tree edits invalidate stale precompiled binaries.
 */
export function computeRustSourceDigest(repoRoot) {
  const statusOut = execFileSync("git", ["status", "--porcelain", "--", "apps/server-rust"], {
    cwd: repoRoot,
    encoding: "utf8",
  });
  const diffOut = execFileSync("git", ["diff", "HEAD", "--", "apps/server-rust"], {
    cwd: repoRoot,
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
  });

  return crypto.createHash("sha256").update(statusOut).update("\0").update(diffOut).digest("hex");
}

function loadManifest(manifestPath) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- verified contract path provided by caller
  if (!fs.existsSync(manifestPath)) {
    throw new Error(`Precompiled E2E backend manifest not found: ${manifestPath}`);
  }

  let manifest;
  try {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- verified contract path provided by caller
    manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  } catch (err) {
    throw new Error(`Invalid JSON in E2E backend manifest (${manifestPath}): ${err.message}`, {
      cause: err,
    });
  }

  if (!manifest || typeof manifest !== "object") {
    throw new Error(`E2E backend manifest must be a JSON object: ${manifestPath}`);
  }

  for (const field of REQUIRED_STRING_FIELDS) {
    const val = manifest[field];
    if (typeof val !== "string" || val.trim().length === 0) {
      throw new Error(`E2E backend manifest missing required field '${field}'`);
    }
  }

  manifest.features = normalizeFeatures(manifest.features, "manifest.features");

  return manifest;
}

function assertBinaryAccessible(binaryPath) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- verified contract path provided by caller
  if (!fs.existsSync(binaryPath)) {
    throw new Error(`Precompiled E2E backend binary not found: ${binaryPath}`);
  }

  try {
    fs.accessSync(binaryPath, fs.constants.X_OK);
  } catch (err) {
    throw new Error(`Precompiled E2E backend binary is not executable: ${binaryPath}`, {
      cause: err,
    });
  }
}

function assertManifestMatchesHost(
  manifest,
  {
    binaryPath,
    expectedProfile,
    expectedGitSha,
    expectedSourceDigest,
    expectedFeatures,
    expectedPlatform,
    expectedArch,
  },
) {
  if (path.resolve(manifest.binaryPath) !== path.resolve(binaryPath)) {
    throw new Error(
      `Precompiled binary path mismatch: manifest=${manifest.binaryPath}, E2E_BACKEND_BIN=${binaryPath}`,
    );
  }

  if (manifest.platform !== expectedPlatform || manifest.arch !== expectedArch) {
    throw new Error(
      `Precompiled binary platform/arch mismatch: manifest=${manifest.platform}/${manifest.arch}, host=${expectedPlatform}/${expectedArch}`,
    );
  }

  if (manifest.profile !== expectedProfile) {
    throw new Error(
      `Precompiled binary profile mismatch: manifest=${manifest.profile}, expected=${expectedProfile}`,
    );
  }

  if (manifest.gitSha !== expectedGitSha) {
    throw new Error(
      `Precompiled binary revision mismatch: manifest=${manifest.gitSha}, expected=${expectedGitSha}`,
    );
  }

  if (expectedSourceDigest && manifest.sourceDigest !== expectedSourceDigest) {
    throw new Error(
      `Precompiled binary is stale for local uncommitted Rust changes: manifest=${manifest.sourceDigest.slice(0, 12)}, current=${expectedSourceDigest.slice(0, 12)}`,
    );
  }

  const normalizedExpected = normalizeFeatures(expectedFeatures, "expectedFeatures");
  if (JSON.stringify(manifest.features) !== JSON.stringify(normalizedExpected)) {
    throw new Error(
      `Precompiled binary features mismatch: manifest=[${manifest.features.join(",")}], expected=[${normalizedExpected.join(",")}]`,
    );
  }
}

/**
 * Strictly verifies a precompiled E2E backend binary against its integrity manifest.
 * Note: SHA-256 verifies file integrity against tampering/staleness; it is not a
 * cryptographic signature.
 */
export function verifyPrecompiledBinaryContract({
  binaryPath,
  manifestPath,
  expectedProfile = "debug",
  expectedGitSha,
  expectedSourceDigest,
  expectedFeatures = ["default"],
  expectedPlatform = process.platform,
  expectedArch = process.arch,
}) {
  if (!binaryPath || typeof binaryPath !== "string") {
    throw new Error("E2E_BACKEND_BIN is required when E2E_NO_CARGO_BUILD=1");
  }

  if (!manifestPath || typeof manifestPath !== "string") {
    throw new Error("E2E_BACKEND_MANIFEST is required when using a precompiled E2E binary");
  }

  if (!expectedGitSha || typeof expectedGitSha !== "string" || !expectedGitSha.trim()) {
    throw new Error("Expected Git revision is required to verify precompiled E2E binary");
  }

  assertBinaryAccessible(binaryPath);

  const manifest = loadManifest(manifestPath);
  assertManifestMatchesHost(manifest, {
    binaryPath,
    expectedProfile,
    expectedGitSha,
    expectedSourceDigest,
    expectedFeatures,
    expectedPlatform,
    expectedArch,
  });

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- verified contract path provided by caller
  const binaryBytes = fs.readFileSync(binaryPath);
  const actualSha256 = crypto.createHash("sha256").update(binaryBytes).digest("hex");
  if (manifest.sha256 !== actualSha256) {
    throw new Error(
      `Precompiled binary SHA-256 mismatch: manifest=${manifest.sha256}, actual=${actualSha256}`,
    );
  }

  return manifest;
}
