import copy
import importlib.util
import json
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).parents[1]
SPEC = importlib.util.spec_from_file_location("image_promotion", ROOT / "promote-image-pair.py")
promotion = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(promotion)
SHA = "a" * 40


def descriptor(digest, sha=SHA, architectures=("amd64", "arm64")):
    return {"digest": "sha256:" + digest * 64, "annotations": {"org.opencontainers.image.revision": sha}, "manifests": [{"digest": "sha256:" + a[0] * 64, "platform": {"os": "linux", "architecture": a}} for a in architectures]}


class FakeDocker:
    def __init__(self):
        self.new = [descriptor("a"), descriptor("b")]
        self.old = [descriptor("c", sha="b" * 40), descriptor("d", sha="b" * 40)]
        self.current = copy.deepcopy(self.old)
        self.fail = False
        self.fail_rollback = False
        self.calls = []
        self.anchors = {}

    def __call__(self, args, **kwargs):
        self.calls.append(args)
        if args[3] == "inspect":
            if args[4] == "--raw":
                source = args[5]
                index = 0 if "-backend@" in source else 1
                digest = source.split("@", 1)[1]
                value = next(v for v in self.new + self.old if v["digest"] == digest)
                return subprocess.CompletedProcess(args, 0, json.dumps(value), "")
            reference = args[4]
            index = 0 if "-backend:" in reference or "-backend@" in reference else 1
            if "@" in reference:
                value = next(v for v in self.new + self.old if v["digest"] == reference.split("@", 1)[1])
            elif ":recovery-" in reference or reference.endswith(":rollback"):
                value = self.anchors.get(reference)
                if value is None:
                    return subprocess.CompletedProcess(args, 1, "", "manifest unknown")
            else:
                value = self.new[index] if reference.endswith(":" + SHA) else self.current[index]
            if value is None:
                return subprocess.CompletedProcess(args, 1, "", "manifest unknown")
            return subprocess.CompletedProcess(args, 0, json.dumps(value), "")
        target, source = args[args.index("--tag") + 1], args[-1]
        index = 0 if "-backend:" in target else 1
        is_new = source.endswith(self.new[index]["digest"])
        if self.fail and index == 1 and is_new:
            return subprocess.CompletedProcess(args, 1, "", "Registry unavailable")
        if ":recovery-" in target or target.endswith(":rollback"):
            self.anchors[target] = copy.deepcopy(self.new[index] if is_new else self.old[index])
            return subprocess.CompletedProcess(args, 0, "", "")
        if self.fail_rollback and not is_new:
            return subprocess.CompletedProcess(args, 1, "", "Registry unavailable")
        self.current[index] = copy.deepcopy(self.new[index] if is_new else self.old[index])
        return subprocess.CompletedProcess(args, 0, "", "")


class ImagePublicationTests(unittest.TestCase):
    def test_promotes_both_verified_architectures_for_the_same_sha(self):
        docker = FakeDocker()
        promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.new)
        self.assertEqual(len(docker.anchors), 2)
        self.assertEqual(sum(call[3] == "create" and call[call.index("--tag") + 1].endswith(":latest") for call in docker.calls), 2)

    def test_reexecution_is_idempotent(self):
        docker = FakeDocker()
        promotion.promote("owner/repo", SHA, "latest", run=docker)
        docker.calls.clear()
        promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertFalse(any(call[3] == "create" for call in docker.calls))

    def test_interrupted_partial_promotion_recovers_from_persistent_anchors(self):
        docker = FakeDocker()
        for index, service in enumerate(("backend", "frontend")):
            docker.anchors[f"ghcr.io/owner/repo-{service}:recovery-latest"] = copy.deepcopy(docker.old[index])
        docker.current[0] = copy.deepcopy(docker.new[0])
        promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.new)
        latest_sources = [call[-1] for call in docker.calls if call[3] == "create" and call[call.index("--tag") + 1].endswith(":latest")]
        self.assertTrue(latest_sources[0].endswith(docker.old[0]["digest"]))
        self.assertTrue(latest_sources[1].endswith(docker.old[1]["digest"]))

    def test_first_publication_partial_pair_finishes_only_verified_new_digests(self):
        docker = FakeDocker()
        docker.current = [copy.deepcopy(docker.new[0]), None]
        promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.new)
        self.assertEqual(docker.anchors, {})

    def test_partial_pair_without_recovery_roots_is_fail_closed(self):
        docker = FakeDocker()
        docker.current[0] = copy.deepcopy(docker.new[0])
        with self.assertRaises(promotion.PromotionError):
            promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertFalse(any(call[3] == "create" for call in docker.calls))

    def test_missing_arm64_stops_before_changing_either_tag(self):
        docker = FakeDocker()
        docker.new[1] = descriptor("b", architectures=("amd64",))
        with self.assertRaises(ValueError):
            promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.old)
        self.assertFalse(any(call[3] == "create" for call in docker.calls))

    def test_mismatched_service_revisions_stop_publication(self):
        docker = FakeDocker()
        docker.new[1]["annotations"]["org.opencontainers.image.revision"] = "b" * 40
        with self.assertRaises(ValueError):
            promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.old)

    def test_failed_second_promotion_restores_both_previous_digests(self):
        docker = FakeDocker()
        docker.fail = True
        with self.assertRaisesRegex(promotion.PromotionError, "restored"):
            promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.old)

    def test_failed_compensation_does_not_report_success(self):
        docker = FakeDocker()
        docker.fail = True
        docker.fail_rollback = True
        with self.assertRaisesRegex(promotion.PromotionError, "rollback is incomplete"):
            promotion.promote("owner/repo", SHA, "latest", run=docker)

    def test_compensation_is_verified_not_assumed_from_success_exit_status(self):
        docker = FakeDocker()
        docker.fail = True
        def silent_failed_restore(args, **kwargs):
            if args[3] == "create" and args[args.index("--tag") + 1].endswith("-backend:latest") and args[-1].endswith(docker.old[0]["digest"]):
                return subprocess.CompletedProcess(args, 0, "", "")
            return docker(args, **kwargs)
        with self.assertRaisesRegex(promotion.PromotionError, "rollback is incomplete"):
            promotion.promote("owner/repo", SHA, "latest", run=silent_failed_restore)

    def test_authorization_failure_is_not_treated_as_a_missing_tag(self):
        def docker(args, **kwargs):
            return subprocess.CompletedProcess(args, 1, "", "403 Forbidden")
        with self.assertRaises(promotion.PromotionError):
            promotion.inspect("ghcr.io/owner/repo:production", docker, optional=True)

    def test_attestations_are_allowed_without_counting_as_a_platform(self):
        value = descriptor("a")
        value["manifests"].append({"platform": {"os": "unknown", "architecture": "unknown"}})
        promotion.verifier.verify([value, value], SHA)

    def test_duplicate_or_extra_platforms_are_rejected(self):
        for architectures in [("arm64", "arm64"), ("amd64", "arm64", "arm")]:
            value = descriptor("a", architectures=architectures)
            with self.assertRaises(ValueError):
                promotion.verifier.verify([value, value], SHA)


if __name__ == "__main__":
    unittest.main()
