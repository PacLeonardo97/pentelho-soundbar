"""Production authorization regression tests."""

import importlib.util
import os
import unittest
from pathlib import Path
from unittest.mock import patch


SCRIPT = (
    Path(__file__).resolve().parents[1]
    / "authorize-production.py"
)

SPEC = importlib.util.spec_from_file_location(
    "authorize_production", SCRIPT
)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)

REPOSITORY = "example/pentelho-soundbar"
PRODUCTION_SHA = "a" * 40
VALIDATED_SHA = "b" * 40
HEAD_SHA = "c" * 40
TREE_SHA = "d" * 40

ENVIRONMENT = {
    "GITHUB_REPOSITORY": REPOSITORY,
    "GITHUB_SHA": PRODUCTION_SHA,
    "GITHUB_REF": "refs/heads/main",
    "GITHUB_EVENT_NAME": "push",
}


class ProductionAuthorizationTests(unittest.TestCase):

    def setUp(self):
        self.pr = {
            "number": 42,
            "base": {"ref": "main"},
            "head": {"sha": HEAD_SHA},
            "merge_commit_sha": PRODUCTION_SHA,
            "merged_at": "2026-12-18T12:00:00Z",
        }

        self.run = {
            "id": 123,
            "run_attempt": 1,
            "conclusion": "success",
        }

        self.job = {
            "name": "Quality Gate",
            "conclusion": "success",
        }

        self.artifact = {
            "id": 456,
            "name": "validated-source-1",
            "expired": False,
        }

        self.evidence = {
            "tree": TREE_SHA,
            "sha": VALIDATED_SHA,
            "ref": "refs/pull/42/merge",
            "run_id": 123,
            "run_attempt": 1,
        }

        self.validated_tree = TREE_SHA
        self.pull_requests = [self.pr]
        self.runs = [self.run]
        self.jobs = [self.job]
        self.artifacts = [self.artifact]

    def api(self, endpoint):
        prefix = f"repos/{REPOSITORY}"

        if endpoint == f"{prefix}/commits/{PRODUCTION_SHA}":
            return {"commit": {"tree": {"sha": TREE_SHA}}}

        if endpoint == f"{prefix}/git/commits/{VALIDATED_SHA}":
            return {"tree": {"sha": self.validated_tree}}

        raise AssertionError(f"Unexpected API request: {endpoint}")

    def paginated(self, endpoint, key=None):
        if endpoint.endswith(f"/commits/{PRODUCTION_SHA}/pulls"):
            return iter(self.pull_requests)

        if "/actions/workflows/ci.yml/runs?" in endpoint:
            return iter(self.runs)

        if endpoint.endswith("/attempts/1/jobs"):
            return iter(self.jobs)

        if endpoint.endswith("/runs/123/artifacts"):
            return iter(self.artifacts)

        raise AssertionError(f"Unexpected endpoint: {endpoint}")

    def authorize(self, environment=None):
        with (
            patch.dict(os.environ, environment or ENVIRONMENT),
            patch.object(MODULE, "api", side_effect=self.api),
            patch.object(
                MODULE, "paginated", side_effect=self.paginated
            ),
            patch.object(
                MODULE, "read_evidence", return_value=self.evidence
            ),
            patch("builtins.print"),
        ):
            MODULE.main()

    def assert_rejected(self):
        with self.assertRaises(RuntimeError):
            self.authorize()

    def test_accept_validated_squash_merge(self):
        self.authorize()

    def test_accept_pending_auxiliary_jobs(self):
        self.run["conclusion"] = None
        self.authorize()

    def test_reject_direct_push_without_pull_request(self):
        self.pull_requests = []
        self.assert_rejected()

    def test_reject_unmerged_pull_request(self):
        self.pr["merged_at"] = None
        self.assert_rejected()

    def test_reject_wrong_merge_commit(self):
        self.pr["merge_commit_sha"] = "e" * 40
        self.assert_rejected()

    def test_reject_missing_ci(self):
        self.runs = []
        self.assert_rejected()

    def test_accept_failed_auxiliary_jobs(self):
        self.run["conclusion"] = "failure"
        self.authorize()

    def test_reject_cancelled_quality_gate(self):
        self.run["conclusion"] = "cancelled"
        self.job["conclusion"] = "cancelled"
        self.assert_rejected()

    def test_reject_failed_quality_gate(self):
        self.job["conclusion"] = "failure"
        self.assert_rejected()

    def test_reject_pending_quality_gate(self):
        self.job["conclusion"] = None
        self.assert_rejected()

    def test_reject_missing_quality_gate(self):
        self.jobs = []
        self.assert_rejected()

    def test_reject_missing_evidence(self):
        self.artifacts = []
        self.assert_rejected()

    def test_reject_expired_evidence(self):
        self.artifact["expired"] = True
        self.assert_rejected()

    def test_reject_wrong_artifact_attempt(self):
        self.artifact["name"] = "validated-source-2"
        self.assert_rejected()

    def test_reject_wrong_evidence_attempt(self):
        self.evidence["run_attempt"] = 2
        self.assert_rejected()

    def test_reject_wrong_evidence_run(self):
        self.evidence["run_id"] = 999
        self.assert_rejected()

    def test_reject_wrong_pull_request(self):
        self.evidence["ref"] = "refs/pull/99/merge"
        self.assert_rejected()

    def test_reject_different_source_tree(self):
        self.evidence["tree"] = "e" * 40
        self.assert_rejected()

    def test_reject_different_validated_commit_tree(self):
        self.validated_tree = "e" * 40
        self.assert_rejected()

    def test_reject_invalid_validated_sha(self):
        self.evidence["sha"] = "invalid"
        self.assert_rejected()

    def test_reject_missing_validated_sha(self):
        del self.evidence["sha"]
        self.assert_rejected()

    def test_reject_feature_branch(self):
        environment = dict(ENVIRONMENT)
        environment["GITHUB_REF"] = "refs/heads/feature"

        with self.assertRaises(RuntimeError):
            self.authorize(environment)

    def test_accept_manual_production_deployment(self):
        environment = dict(ENVIRONMENT)
        environment["GITHUB_EVENT_NAME"] = "workflow_dispatch"
        self.authorize(environment)

    def test_reject_manual_deployment_without_evidence(self):
        environment = dict(ENVIRONMENT)
        environment["GITHUB_EVENT_NAME"] = "workflow_dispatch"
        self.artifacts = []

        with self.assertRaises(RuntimeError):
            self.authorize(environment)

    def test_reject_non_push_event(self):
        environment = dict(ENVIRONMENT)
        environment["GITHUB_EVENT_NAME"] = "pull_request"

        with self.assertRaises(RuntimeError):
            self.authorize(environment)


if __name__ == "__main__":
    unittest.main()
