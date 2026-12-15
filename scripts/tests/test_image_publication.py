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

    def __call__(self, args, **kwargs):
        self.calls.append(args)
        if args[3] == "inspect":
            if args[4] == "--raw":
                source = args[5]
                index = 0 if "-backend@" in source else 1
                return subprocess.CompletedProcess(args, 0, json.dumps(self.new[index]), "")
            reference = args[4]
            index = 0 if "-backend:" in reference else 1
            value = self.new[index] if reference.endswith(":" + SHA) else self.current[index]
            return subprocess.CompletedProcess(args, 0, json.dumps(value), "")
        target, source = args[args.index("--tag") + 1], args[-1]
        index = 0 if "-backend:" in target else 1
        is_new = source.endswith(self.new[index]["digest"])
        if self.fail and index == 1 and is_new:
            return subprocess.CompletedProcess(args, 1, "", "Registry unavailable")
        if self.fail_rollback and not is_new:
            return subprocess.CompletedProcess(args, 1, "", "Registry unavailable")
        self.current[index] = copy.deepcopy(self.new[index] if is_new else self.old[index])
        return subprocess.CompletedProcess(args, 0, "", "")


class ImagePublicationTests(unittest.TestCase):
    def test_promotes_both_verified_architectures_for_the_same_sha(self):
        docker = FakeDocker()
        promotion.promote("owner/repo", SHA, "latest", run=docker)
        self.assertEqual(docker.current, docker.new)
        self.assertEqual(sum(call[3] == "create" for call in docker.calls), 2)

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
