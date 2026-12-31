#!/usr/bin/env node
/**
 * Explicit backend preparation script for Playwright real-backend E2E tests.
 * Compiles `soundbot-server` incrementally via the pinned Rust toolchain with the
 * exact declared Cargo features and emits an integrity manifest (revision, dirty-tree
 * source digest, platform, arch, profile, features, binaryPath, sha256) so Playwright
 * can verify and launch the binary without invoking Cargo at test startup.
 */
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { computeRustSourceDigest, normalizeFeatures } from "./e2e-backend-manifest.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const serverDir = path.join(repoRoot, "apps/server-rust");
const manifestCargoPath = path.join(serverDir, "Cargo.toml");
const toolchainScript = path.join(repoRoot, "scripts/toolchain.sh");

const profile = process.env.E2E_CARGO_PROFILE === "release" ? "release" : "debug";
const features = normalizeFeatures(
  (process.env.E2E_CARGO_FEATURES ?? "default")
    .split(",")
    .map((f) => f.trim())
    .filter(Boolean),
  "E2E_CARGO_FEATURES",
);
const outputManifest =
  process.env.E2E_BACKEND_MANIFEST || path.join(repoRoot, ".cache/e2e-backend-manifest.json");

function resolveTargetDir() {
  const raw = execFileSync(
    "bash",
    [
      toolchainScript,
      "exec",
      "rust",
      "cargo",
      "metadata",
      "--no-deps",
      "--format-version",
      "1",
      "--manifest-path",
      manifestCargoPath,
    ],
    { cwd: repoRoot, encoding: "utf8" },
  );

  return JSON.parse(raw).target_directory;
}

function resolveGitSha() {
  if (process.env.GITHUB_SHA) return process.env.GITHUB_SHA;
  try {
    return execFileSync("git", ["rev-parse", "HEAD"], {
      cwd: repoRoot,
      encoding: "utf8",
    }).trim();
  } catch (err) {
    throw new Error("Unable to determine git revision (set GITHUB_SHA or run inside git repo)", {
      cause: err,
    });
  }
}

const targetDir = resolveTargetDir();
const exeName = process.platform === "win32" ? "soundbot-server.exe" : "soundbot-server";
const binaryPath = path.join(targetDir, profile, exeName);

const cargoArgs = [
  toolchainScript,
  "exec",
  "rust",
  "cargo",
  "build",
  "--locked",
  "--manifest-path",
  manifestCargoPath,
  "--bin",
  "soundbot-server",
];
if (profile === "release") {
  cargoArgs.push("--release");
}

// Pass exact features to Cargo so manifest.features strictly matches the compiled binary.
const hasDefault = features.includes("default");
const extraFeatures = features.filter((f) => f !== "default");
if (!hasDefault) {
  cargoArgs.push("--no-default-features");
}

if (extraFeatures.length > 0) {
  cargoArgs.push("--features", extraFeatures.join(","));
}

process.stdout.write(
  `[e2e-prepare] Building soundbot-server (profile=${profile}, features=${features.join(",")})...\n`,
);
execFileSync("bash", cargoArgs, { cwd: repoRoot, stdio: "inherit" });

// eslint-disable-next-line security/detect-non-literal-fs-filename -- resolved from cargo metadata target_directory
if (!fs.existsSync(binaryPath)) {
  throw new Error(`Compiled binary not found at ${binaryPath}`);
}

// eslint-disable-next-line security/detect-non-literal-fs-filename -- resolved from cargo metadata target_directory
const sha256 = crypto.createHash("sha256").update(fs.readFileSync(binaryPath)).digest("hex");
const manifest = {
  binaryPath,
  gitSha: resolveGitSha(),
  sourceDigest: computeRustSourceDigest(repoRoot),
  platform: process.platform,
  arch: process.arch,
  profile,
  features,
  sha256,
  builtAt: new Date().toISOString(),
};

// eslint-disable-next-line security/detect-non-literal-fs-filename -- controlled outputManifest path under repo
fs.mkdirSync(path.dirname(outputManifest), { recursive: true });
// eslint-disable-next-line security/detect-non-literal-fs-filename -- controlled outputManifest path under repo
fs.writeFileSync(outputManifest, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");

if (process.env.GITHUB_ENV) {
  // eslint-disable-next-line security/detect-non-literal-fs-filename -- GitHub Actions standard GITHUB_ENV file
  fs.appendFileSync(
    process.env.GITHUB_ENV,
    `E2E_BACKEND_BIN=${binaryPath}\nE2E_BACKEND_MANIFEST=${outputManifest}\n`,
  );
}

process.stdout.write(
  `[e2e-prepare] Integrity manifest written to ${outputManifest} (sha256=${sha256.slice(0, 12)}, arch=${process.arch}, profile=${profile}, features=${features.join(",")})\n`,
);
