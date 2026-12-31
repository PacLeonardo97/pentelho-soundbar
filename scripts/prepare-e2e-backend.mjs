#!/usr/bin/env node
/**
 * Explicit backend preparation script for Playwright real-backend E2E tests.
 * Compiles `soundbot-server` incrementally via the pinned Rust toolchain and emits
 * a metadata & SHA-256 integrity manifest (revision, platform, arch, profile, features,
 * binaryPath, sha256) so Playwright can verify and launch the binary without invoking
 * Cargo at test startup.
 */
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const serverDir = path.join(repoRoot, "apps/server-rust");
const manifestCargoPath = path.join(serverDir, "Cargo.toml");
const toolchainScript = path.join(repoRoot, "scripts/toolchain.sh");

const profile = process.env.E2E_CARGO_PROFILE === "release" ? "release" : "debug";
const features = (process.env.E2E_CARGO_FEATURES ?? "default")
  .split(",")
  .map((f) => f.trim())
  .filter(Boolean);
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
  } catch {
    throw new Error("Unable to determine git revision (set GITHUB_SHA or run inside git repo)");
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

process.stdout.write(`[e2e-prepare] Building soundbot-server (${profile})...\n`);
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
