import fcntl
import json
import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "storage-manager.mjs"


def run_storage(
    args: list[str],
    *,
    repo_root: Path,
    extra_env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env["STORAGE_REPO_ROOT"] = str(repo_root)
    env["STORAGE_NO_CARGO"] = "1"
    env["STORAGE_SKIP_PROCESS_SCAN"] = "1"
    if extra_env:
        env.update(extra_env)
    return subprocess.run(
        ["node", str(SCRIPT), *args],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )


def build_fake_repo(tmp: Path) -> dict[str, Path]:
    """Creates an isolated synthetic repository tree with artifacts and preserved data."""
    paths = {
        "debug_bin": tmp / "apps/server-rust/target/debug/soundbot-server",
        "debug_obj": tmp / "apps/server-rust/target/debug/build/crate/out/obj.o",
        "release_bin": tmp / "apps/server-rust/target/release/soundbot-server",
        "coverage_obj": tmp / "packages/code-quality/.cache/rust-target/debug/cov.rlib",
        "coverage_lcov": tmp / "packages/code-quality/.cache/reports/rust.lcov",
        "doc_html": tmp / "apps/server-rust/target/doc/index.html",
        "flycheck": tmp / "apps/server-rust/target/flycheck0/stderr",
        "voice_bin": tmp / "apps/server-rust/target/voice-native/install/bin/piper_exe",
        "db": tmp / "apps/server-rust/data/database/soundbot.db",
        "model": tmp / "apps/server-rust/data/models/whisper/ggml-tiny.bin",
        "sound": tmp / "apps/server-rust/data/sounds/sample.wav",
        "video": tmp / "apps/server-rust/data/videos/sample.mp4",
        "identity": tmp / "apps/server-rust/data/identity/bot.ini",
        "env_file": tmp / ".env",
        "e2e_manifest": tmp / ".cache/e2e-backend-manifest.json",
    }
    for key, p in paths.items():
        p.parent.mkdir(parents=True, exist_ok=True)
        if key == "e2e_manifest":
            manifest = {
                "binaryPath": str(paths["debug_bin"]),
                "profile": "debug",
                "gitSha": "deadbeef",
                "sourceDigest": "0" * 64,
                "platform": "darwin",
                "arch": "arm64",
                "features": ["default"],
                "sha256": "1" * 64,
            }
            p.write_text(json.dumps(manifest), encoding="utf-8")
        else:
            p.write_bytes(b"x" * 16384)
    return paths


class StorageManagerTests(unittest.TestCase):
    def test_status_reports_categories_hardlinks_and_missing_dirs(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            paths = build_fake_repo(repo)
            # Create a hardlink inside target/debug to verify logical vs allocated deduplication
            hardlink_path = repo / "apps/server-rust/target/debug/build/crate/out/obj_link.o"
            os.link(paths["debug_obj"], hardlink_path)

            res = run_storage(["status", "--json"], repo_root=repo)
            self.assertEqual(res.returncode, 0, res.stderr)
            report = json.loads(res.stdout)

            self.assertEqual(report["alert"]["level"], "ok")
            self.assertIsNotNone(report["filesystem"])
            self.assertGreater(report["filesystem"]["availableBytes"], 0)
            self.assertGreater(report["rustArtifacts"]["allocatedBytes"], 0)
            self.assertGreater(
                report["rustArtifacts"]["logicalBytes"],
                report["rustArtifacts"]["allocatedBytes"] - 16384,
            )

            debug_entry = next(
                e for e in report["rustArtifacts"]["entries"] if e["id"] == "debug"
            )
            self.assertEqual(debug_entry["usage"]["hardlinkedDuplicates"], 1)

            # Empty repo with missing directories should also succeed cleanly
            with tempfile.TemporaryDirectory() as empty_td:
                res_empty = run_storage(["status", "--json"], repo_root=Path(empty_td))
                self.assertEqual(res_empty.returncode, 0, res_empty.stderr)
                empty_report = json.loads(res_empty.stdout)
                self.assertEqual(empty_report["rustArtifacts"]["allocatedBytes"], 0)

    def test_configurable_alerts_only_count_rust_artifacts_and_never_block(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            build_fake_repo(repo)

            # Tiny thresholds trigger warning and critical while still exiting 0 (non-blocking)
            res_warn = run_storage(
                ["status", "--json", "--warn-gb", "0.00001", "--critical-gb", "100"],
                repo_root=repo,
            )
            self.assertEqual(res_warn.returncode, 0, res_warn.stderr)
            self.assertEqual(json.loads(res_warn.stdout)["alert"]["level"], "warning")

            res_crit = run_storage(
                ["status", "--json", "--warn-gb", "0.000005", "--critical-gb", "0.00001"],
                repo_root=repo,
            )
            self.assertEqual(res_crit.returncode, 0, res_crit.stderr)
            self.assertEqual(json.loads(res_crit.stdout)["alert"]["level"], "critical")

            # Invalid threshold order (critical <= warn) must fail
            res_bad = run_storage(
                ["status", "--warn-gb", "50", "--critical-gb", "25"],
                repo_root=repo,
            )
            self.assertNotEqual(res_bad.returncode, 0)

    def test_dry_run_makes_zero_mutations_and_estimates_reclaimable_space(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            paths = build_fake_repo(repo)

            res = run_storage(["clean", "--dry-run", "--json"], repo_root=repo)
            self.assertEqual(res.returncode, 0, res.stderr)
            preview = json.loads(res.stdout)
            self.assertEqual(preview["mode"], "dry-run")
            self.assertGreater(preview["reclaimableAllocatedBytes"], 0)
            self.assertTrue(preview["willInvalidateE2eManifest"])

            # Every single file must remain untouched
            for name, p in paths.items():
                self.assertTrue(p.exists(), f"dry-run unexpectedly deleted {name}: {p}")

    def test_clean_requires_explicit_confirmation_in_non_interactive_mode(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            paths = build_fake_repo(repo)

            res = run_storage(["clean", "--scope", "debug"], repo_root=repo)
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("Explicit confirmation is required", res.stderr)
            self.assertTrue(paths["debug_bin"].exists())

    def test_selective_clean_preserves_data_and_handles_e2e_manifest(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            paths = build_fake_repo(repo)

            # 1. Clean coverage only: debug, release, e2e_manifest, and all preserved data stay intact
            res_cov = run_storage(
                ["clean", "--scope", "coverage", "--yes", "--json"],
                repo_root=repo,
            )
            self.assertEqual(res_cov.returncode, 0, res_cov.stderr)
            cov_data = json.loads(res_cov.stdout)
            self.assertFalse(cov_data["manifestInvalidated"])
            self.assertFalse(paths["coverage_obj"].exists())
            self.assertFalse(paths["coverage_lcov"].exists())
            self.assertTrue(paths["debug_bin"].exists())
            self.assertTrue(paths["release_bin"].exists())
            self.assertTrue(paths["e2e_manifest"].exists())

            # 2. Clean debug: removes debug & flycheck and invalidates debug E2E manifest, preserves release & data
            res_dbg = run_storage(
                ["clean", "--scope", "debug", "--yes", "--json"],
                repo_root=repo,
            )
            self.assertEqual(res_dbg.returncode, 0, res_dbg.stderr)
            dbg_data = json.loads(res_dbg.stdout)
            self.assertTrue(dbg_data["manifestInvalidated"])
            self.assertFalse(paths["debug_bin"].exists())
            self.assertFalse(paths["flycheck"].exists())
            self.assertFalse(paths["e2e_manifest"].exists())
            self.assertTrue(paths["release_bin"].exists())

            # 3. Clean all: removes release & doc, strictly preserves voice-native, data/, and .env
            res_all = run_storage(["clean", "--yes", "--json"], repo_root=repo)
            self.assertEqual(res_all.returncode, 0, res_all.stderr)
            self.assertFalse(paths["release_bin"].exists())
            self.assertFalse(paths["doc_html"].exists())

            for preserved_key in (
                "voice_bin",
                "db",
                "model",
                "sound",
                "video",
                "identity",
                "env_file",
            ):
                self.assertTrue(
                    paths[preserved_key].exists(),
                    f"CRITICAL: preserved file '{preserved_key}' was removed!",
                )

    def test_refuses_symlinks_and_external_paths(self):
        with tempfile.TemporaryDirectory() as td, tempfile.TemporaryDirectory() as external_td:
            repo = Path(td)
            external_dir = Path(external_td)
            victim = external_dir / "precious.txt"
            victim.write_text("do not delete", encoding="utf-8")

            # Replace target/debug with a symlink to external_dir
            target_dir = repo / "apps/server-rust/target"
            target_dir.mkdir(parents=True, exist_ok=True)
            os.symlink(external_dir, target_dir / "debug")

            res = run_storage(["clean", "--scope", "debug", "--yes"], repo_root=repo)
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("Refusing symlink", res.stderr)
            self.assertTrue(victim.exists(), "Symlink target outside repo must NEVER be deleted")

            # Direct check of assertSafeRepoSubpath rejecting traversal
            traversal_check = subprocess.run(
                [
                    "node",
                    "--input-type=module",
                    "-e",
                    (
                        f"import {{ assertSafeRepoSubpath }} from {json.dumps(SCRIPT.as_uri())};"
                        f"assertSafeRepoSubpath({json.dumps(str(repo))}, '../outside', 'test');"
                    ),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(traversal_check.returncode, 0)
            self.assertIn("Refusing unsafe test outside repository root", traversal_check.stderr)

            # External CARGO_TARGET_DIR warning must not delete external_dir
            res_ext = run_storage(
                ["status", "--json"],
                repo_root=repo,
                extra_env={"CARGO_TARGET_DIR": str(external_dir)},
            )
            self.assertEqual(res_ext.returncode, 0, res_ext.stderr)
            report = json.loads(res_ext.stdout)
            self.assertTrue(any("outside the repository" in w for w in report["warnings"]))
            self.assertTrue(victim.exists())

    def test_blocks_cleanup_when_active_cargo_lock_is_held(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            paths = build_fake_repo(repo)
            lock_file = repo / "apps/server-rust/target/.cargo-lock"
            lock_file.write_bytes(b"")

            fd = os.open(lock_file, os.O_RDWR)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                res = run_storage(["clean", "--scope", "debug", "--yes"], repo_root=repo)
                self.assertNotEqual(res.returncode, 0)
                self.assertIn("active build is running", res.stderr)
                self.assertTrue(paths["debug_bin"].exists())
            finally:
                fcntl.flock(fd, fcntl.LOCK_UN)
                os.close(fd)

    def test_handles_permission_errors_gracefully_during_status_scan(self):
        if os.geteuid() == 0:
            self.skipTest("Running as root bypasses chmod 000 permission checks")
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            build_fake_repo(repo)
            locked_dir = repo / "apps/server-rust/target/debug/restricted"
            locked_dir.mkdir(parents=True, exist_ok=True)
            (locked_dir / "secret.o").write_bytes(b"1234")
            os.chmod(locked_dir, 0o000)
            try:
                res = run_storage(["status", "--json"], repo_root=repo)
                self.assertEqual(res.returncode, 0, res.stderr)
                report = json.loads(res.stdout)
                debug_entry = next(
                    e for e in report["rustArtifacts"]["entries"] if e["id"] == "debug"
                )
                self.assertGreaterEqual(debug_entry["usage"]["permissionErrors"], 1)
            finally:
                os.chmod(locked_dir, stat.S_IRWXU)


if __name__ == "__main__":
    unittest.main()
