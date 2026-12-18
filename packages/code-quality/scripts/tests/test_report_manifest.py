"""Regression tests for quality report integrity manifests."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPT = (
    Path(__file__).resolve().parents[1]
    / "coverage-tools"
    / "report-manifest.py"
)

REPORTS = (
    "frontend.lcov",
    "rust.lcov",
    "python.xml",
    "cppcheck.xml",
)


class ReportManifestTests(unittest.TestCase):

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(
            prefix="report-manifest-tests-"
        )
        self.addCleanup(temporary.cleanup)

        self.root = Path(temporary.name)
        self.manifest = self.root / "manifest.json"

        for name in REPORTS:
            (self.root / name).write_text(
                f"Fixture content: {name}\n"
            )

    def invoke(
        self,
        operation="verify",
        sha="a" * 40,
        ref="refs/heads/main",
        repository="example/test-fixture",
        run_id=123,
        attempt=1,
        reports=REPORTS,
        manifest=None,
    ):
        return subprocess.run(
            [
                sys.executable,
                "-B",
                str(SCRIPT),
                operation,
                "--directory", str(self.root),
                "--manifest", str(manifest or self.manifest),
                "--repository", repository,
                "--ref", ref,
                "--sha", sha,
                "--run-id", str(run_id),
                "--run-attempt", str(attempt),
                "--reports", *reports,
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )

    def assert_success(self, result):
        self.assertEqual(
            result.returncode,
            0,
            result.stdout + result.stderr,
        )

    def assert_failure(self, result):
        self.assertNotEqual(
            result.returncode,
            0,
            result.stdout + result.stderr,
        )

    def create(self):
        self.assert_success(self.invoke("create"))

    def test_create_manifest(self):
        self.create()
        self.assertTrue(self.manifest.is_file())

    def test_verify_valid_manifest(self):
        self.create()
        self.assert_success(self.invoke())

    def test_reject_manifest_overwrite(self):
        self.create()
        original = self.manifest.read_bytes()
        self.assert_failure(self.invoke("create"))
        self.assertEqual(
            original,
            self.manifest.read_bytes(),
        )

    def test_reject_different_sha(self):
        self.create()
        self.assert_failure(self.invoke(sha="b" * 40))

    def test_reject_invalid_sha(self):
        self.assert_failure(
            self.invoke("create", sha="invalid")
        )

    def test_accept_pull_request(self):
        ref = "refs/pull/123/merge"
        self.assert_success(self.invoke("create", ref=ref))
        self.assert_success(self.invoke(ref=ref))

    def test_accept_merge_queue(self):
        ref = "refs/heads/gh-readonly-queue/main/pr-123"
        self.assert_success(self.invoke("create", ref=ref))
        self.assert_success(self.invoke(ref=ref))

    def test_reject_feature_branch(self):
        self.assert_failure(
            self.invoke(
                "create",
                ref="refs/heads/feature",
            )
        )

    def test_reject_different_repository(self):
        self.create()
        self.assert_failure(
            self.invoke(repository="example/another")
        )

    def test_reject_invalid_repository(self):
        self.assert_failure(
            self.invoke("create", repository="invalid")
        )

    def test_reject_different_run_id(self):
        self.create()
        self.assert_failure(self.invoke(run_id=456))

    def test_reject_different_attempt(self):
        self.create()
        self.assert_failure(self.invoke(attempt=2))

    def test_reject_invalid_run_id(self):
        self.assert_failure(
            self.invoke("create", run_id=0)
        )

    def test_reject_invalid_attempt(self):
        self.assert_failure(
            self.invoke("create", attempt=0)
        )

    def test_reject_duplicate_reports(self):
        self.assert_failure(
            self.invoke(
                "create",
                reports=REPORTS + (REPORTS[0],),
            )
        )

    def test_reject_unexpected_report(self):
        self.assert_failure(
            self.invoke(
                "create",
                reports=REPORTS + ("unexpected.xml",),
            )
        )

    def test_reject_incomplete_report_set(self):
        self.create()
        self.assert_failure(
            self.invoke(reports=REPORTS[:-1])
        )

    def test_reject_modified_report(self):
        self.create()
        (self.root / REPORTS[0]).write_text("tampered")
        self.assert_failure(self.invoke())

    def test_reject_empty_report(self):
        self.create()
        (self.root / REPORTS[0]).write_bytes(b"")
        self.assert_failure(self.invoke())

    def test_reject_missing_report(self):
        self.create()
        (self.root / REPORTS[0]).unlink()
        self.assert_failure(self.invoke())

    def test_reject_report_symlink(self):
        self.create()

        target = self.root / REPORTS[0]
        content = target.read_bytes()

        alternative = self.root / "alternative"
        alternative.write_bytes(content)

        target.unlink()
        target.symlink_to(alternative)

        self.assert_failure(self.invoke())

    def test_reject_modified_manifest(self):
        self.create()
        self.manifest.write_text("{}")
        self.assert_failure(self.invoke())

    def test_reject_invalid_json(self):
        self.create()
        self.manifest.write_text("{invalid")
        self.assert_failure(self.invoke())

    def test_reject_missing_manifest(self):
        self.assert_failure(self.invoke())

    def test_reject_manifest_symlink(self):
        self.create()

        alternative = self.root / "alternative.json"
        self.manifest.rename(alternative)
        self.manifest.symlink_to(alternative)

        self.assert_failure(self.invoke())

    def test_verify_restored_report(self):
        self.create()

        target = self.root / REPORTS[0]
        content = target.read_bytes()

        target.write_text("tampered")
        self.assert_failure(self.invoke())

        target.write_bytes(content)
        self.assert_success(self.invoke())

    def test_backend_partial_manifest(self):
        reports = ("rust.lcov", "cppcheck.xml")

        self.assert_success(
            self.invoke("create", reports=reports)
        )

        self.assert_success(
            self.invoke(reports=reports)
        )

    def test_frontend_partial_manifest(self):
        reports = ("frontend.lcov", "python.xml")

        self.assert_success(
            self.invoke("create", reports=reports)
        )

        self.assert_success(
            self.invoke(reports=reports)
        )

    def test_reject_partial_manifest_as_complete(self):
        self.assert_success(
            self.invoke(
                "create",
                reports=("rust.lcov", "cppcheck.xml"),
            )
        )

        self.assert_failure(self.invoke())


if __name__ == "__main__":
    unittest.main()
