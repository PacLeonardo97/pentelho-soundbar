import hashlib
import json
import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "scripts" / "e2e-backend-manifest.mjs"


def run_verify(payload: dict) -> subprocess.CompletedProcess[str]:
    script = (
        f"import {{ verifyPrecompiledBinaryContract }} from {json.dumps(VERIFIER.as_uri())};"
        f"verifyPrecompiledBinaryContract({json.dumps(payload)});"
        "console.log('VERIFIED_OK');"
    )
    return subprocess.run(
        ["node", "--input-type=module", "-e", script],
        capture_output=True,
        text=True,
        check=False,
    )


class E2EBackendContractTests(unittest.TestCase):
    def _create_fixture(self, tmp: Path):
        bin_path = tmp / "soundbot-server"
        bin_bytes = b"#!/bin/sh\nexit 0\n"
        bin_path.write_bytes(bin_bytes)
        os.chmod(bin_path, 0o755)
        sha256 = hashlib.sha256(bin_bytes).hexdigest()
        manifest_path = tmp / "manifest.json"
        manifest = {
            "binaryPath": str(bin_path),
            "gitSha": "deadbeef1234",
            "sourceDigest": "a" * 64,
            "platform": "darwin" if os.uname().sysname == "Darwin" else "linux",
            "arch": "arm64" if os.uname().machine in ("arm64", "aarch64") else "x64",
            "profile": "debug",
            "features": ["default"],
            "sha256": sha256,
            "builtAt": "2026-12-31T00:00:00Z",
        }
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        return bin_path, manifest_path, manifest

    def test_accepts_valid_precompiled_binary_and_normalizes_features(self):
        with tempfile.TemporaryDirectory() as td:
            bin_path, manifest_path, manifest = self._create_fixture(Path(td))
            manifest["features"] = ["beta", "alpha", "alpha"]
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            res = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedProfile": "debug",
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedFeatures": ["alpha", "beta"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertIn("VERIFIED_OK", res.stdout)

    def test_rejects_missing_manifest_missing_git_sha_and_invalid_features(self):
        with tempfile.TemporaryDirectory() as td:
            bin_path, manifest_path, manifest = self._create_fixture(Path(td))

            # Missing manifest path
            res_missing = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": "",
                    "expectedGitSha": manifest["gitSha"],
                }
            )
            self.assertNotEqual(res_missing.returncode, 0)
            self.assertIn("E2E_BACKEND_MANIFEST is required", res_missing.stderr)

            # Missing expectedGitSha must NOT be silently skipped
            res_no_sha = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": "",
                }
            )
            self.assertNotEqual(res_no_sha.returncode, 0)
            self.assertIn("Expected Git revision is required", res_no_sha.stderr)

            # Invalid feature characters
            bad_feat = dict(manifest, features=["default;rm -rf"])
            manifest_path.write_text(json.dumps(bad_feat), encoding="utf-8")
            res_bad_feat = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(res_bad_feat.returncode, 0)
            self.assertIn("Invalid Cargo feature name", res_bad_feat.stderr)

            # Feature mismatch
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            res_mismatch = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedFeatures": ["custom_feature"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(res_mismatch.returncode, 0)
            self.assertIn("features mismatch", res_mismatch.stderr)

    def test_rejects_dirty_source_sha_revision_arch_profile_path_and_non_executable(self):
        with tempfile.TemporaryDirectory() as td:
            bin_path, manifest_path, manifest = self._create_fixture(Path(td))

            # Uncommitted local source dirty-tree mismatch
            r_dirty = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": "b" * 64,
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(r_dirty.returncode, 0)
            self.assertIn("uncommitted Rust changes", r_dirty.stderr)

            # Bad SHA-256
            bad_sha = dict(manifest, sha256="0" * 64)
            manifest_path.write_text(json.dumps(bad_sha), encoding="utf-8")
            r1 = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(r1.returncode, 0)
            self.assertIn("SHA-256 mismatch", r1.stderr)

            # Stale gitSha
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            r2 = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": "different-sha",
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(r2.returncode, 0)
            self.assertIn("revision mismatch", r2.stderr)

            # Wrong arch
            r3 = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": "riscv64",
                }
            )
            self.assertNotEqual(r3.returncode, 0)
            self.assertIn("platform/arch mismatch", r3.stderr)

            # Wrong profile
            r4 = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedProfile": "release",
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(r4.returncode, 0)
            self.assertIn("profile mismatch", r4.stderr)

            # Wrong binary path
            other_bin = Path(td) / "other-server"
            other_bin.write_bytes(bin_path.read_bytes())
            os.chmod(other_bin, 0o755)
            r_path = run_verify(
                {
                    "binaryPath": str(other_bin),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(r_path.returncode, 0)
            self.assertIn("path mismatch", r_path.stderr)

            # Non-executable binary
            os.chmod(bin_path, stat.S_IRUSR | stat.S_IWUSR)
            r5 = run_verify(
                {
                    "binaryPath": str(bin_path),
                    "manifestPath": str(manifest_path),
                    "expectedGitSha": manifest["gitSha"],
                    "expectedSourceDigest": manifest["sourceDigest"],
                    "expectedPlatform": manifest["platform"],
                    "expectedArch": manifest["arch"],
                }
            )
            self.assertNotEqual(r5.returncode, 0)
            self.assertIn("not executable", r5.stderr)


if __name__ == "__main__":
    unittest.main()
