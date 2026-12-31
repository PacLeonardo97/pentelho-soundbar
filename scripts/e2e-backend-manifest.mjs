import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const REQUIRED_STRING_FIELDS = ["binaryPath", "gitSha", "platform", "arch", "profile", "sha256"];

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

  if (!Array.isArray(manifest.features) || manifest.features.length === 0) {
    throw new Error("E2E backend manifest missing required non-empty array field 'features'");
  }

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
  expectedPlatform = process.platform,
  expectedArch = process.arch,
}) {
  if (!binaryPath || typeof binaryPath !== "string") {
    throw new Error("E2E_BACKEND_BIN is required when E2E_NO_CARGO_BUILD=1");
  }

  if (!manifestPath || typeof manifestPath !== "string") {
    throw new Error("E2E_BACKEND_MANIFEST is required when using a precompiled E2E binary");
  }

  assertBinaryAccessible(binaryPath);

  const manifest = loadManifest(manifestPath);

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

  if (expectedGitSha && manifest.gitSha !== expectedGitSha) {
    throw new Error(
      `Precompiled binary revision mismatch: manifest=${manifest.gitSha}, expected=${expectedGitSha}`,
    );
  }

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
