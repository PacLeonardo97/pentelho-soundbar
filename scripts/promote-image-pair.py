#!/usr/bin/env python3
"""Promote matching GHCR indexes; compensate a partial mutable-tag update."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import time

SPEC = importlib.util.spec_from_file_location("verify_image_pair", Path(__file__).with_name("verify-image-pair.py"))
verifier = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verifier)


class PromotionError(RuntimeError):
    pass


def inspect(reference, run, *, optional=False, require_index=False):
    result = run(["docker", "buildx", "imagetools", "inspect", reference, "--format", "{{json .Manifest}}"], capture_output=True, text=True, timeout=120)
    if result.returncode:
        # Authentication, DNS and network failures must not look like a new tag.
        if optional and re.search(r"manifest unknown|404 Not Found|: not found\s*$", result.stderr):
            return None
        raise PromotionError("Unable to inspect registry reference; promotion blocked")
    try:
        value = json.loads(result.stdout)
        if not re.fullmatch(r"sha256:[0-9a-f]{64}", value["digest"]):
            raise ValueError
        if require_index:
            base = reference.split("@")[0] if "@" in reference else reference.rsplit(":", 1)[0]
            immutable = base + "@" + value["digest"]
            raw = run(["docker", "buildx", "imagetools", "inspect", "--raw", immutable], capture_output=True, text=True, timeout=120)
            if raw.returncode:
                raise PromotionError("Cannot verify immutable source index")
            index = json.loads(raw.stdout)
            if not isinstance(index, dict):
                raise ValueError
            return {**index, "digest": value["digest"]}
        return value
    except (KeyError, TypeError, ValueError):
        raise PromotionError("Invalid registry descriptor; promotion blocked") from None


def tag(image, target, digest, run):
    result = run(["docker", "buildx", "imagetools", "create", "--tag", f"{image}:{target}", "--prefer-index=false", f"{image}@{digest}"], capture_output=True, text=True, timeout=120)
    if result.returncode:
        raise PromotionError("Mutable image-tag update failed")


def matching(pair):
    if any(v is None for v in pair):
        return False
    revisions = [v.get("annotations", {}).get("org.opencontainers.image.revision", "") for v in pair]
    try:
        verifier.verify(pair, revisions)
        return True
    except (ValueError, KeyError, TypeError):
        return False


def is_interrupted_partial(old, new, shas):
    # When a single-SHA full-pair promotion is retried after dying halfway through,
    # exactly one service already points to new while the other still points elsewhere.
    if shas[0] != shas[1]:
        return False
    same = [o is not None and o["digest"] == n["digest"] for o, n in zip(old, new)]
    return any(same) and not all(same)


def protect_pair(repository, pair, target, *, run=subprocess.run):
    images = [f"ghcr.io/{repository.lower()}-{s}" for s in ("backend", "frontend")]
    if not matching(pair):
        raise PromotionError("Recovery pair has no verifiable service revisions")
    for image, value in zip(images, pair):
        tag(image, target, value["digest"], run)
    current = [inspect(f"{image}:{target}", run, require_index=True) for image in images]
    if [v["digest"] for v in current] != [v["digest"] for v in pair]:
        raise PromotionError("Recovery references could not be verified")


def promote(repository, sha, target, *, run=subprocess.run, report=None, backend_sha=None, frontend_sha=None):
    images = [f"ghcr.io/{repository.lower()}-{service}" for service in ("backend", "frontend")]
    shas = [backend_sha or sha, frontend_sha or sha]
    new = [inspect(f"{image}:{service_sha}", run, require_index=True) for image, service_sha in zip(images, shas)]
    verifier.verify(new, shas)
    def entries(pair):
        return {service: {"image": image + "@" + value["digest"], "revision": value.get("annotations", {}).get("org.opencontainers.image.revision", "unknown")} for service, image, value in zip(("teamspeak-soundbot-server", "teamspeak-soundbot-web"), images, pair) if value}
    if report is not None:
        report["new"] = entries(new)
    old = [inspect(f"{image}:{target}", run, optional=True, require_index=True) for image in images]
    if report is not None:
        report["previous"] = entries(old)
    if [v["digest"] if v else None for v in old] == [v["digest"] for v in new]:
        return new
    recovery_tag = f"recovery-{target}"
    if matching(old) and not is_interrupted_partial(old, new, shas):
        # Persist and verify BOTH recovery roots before mutating either service.
        # These non-SHA tags are protected recursively by existing GHCR retention.
        protect_pair(repository, old, recovery_tag, run=run)
    elif any(v is not None for v in old):
        recovery = [inspect(f"{image}:{recovery_tag}", run, optional=True, require_index=True) for image in images]
        if matching(recovery):
            if any(v is not None and v["digest"] not in {new[i]["digest"], recovery[i]["digest"]} for i, v in enumerate(old)):
                raise PromotionError("Existing mutable tags are incomplete; no safe recovery pair")
            old = recovery
            if report is not None:
                report["previous"] = entries(old)
            protect_pair(repository, old, target, run=run)
        elif all(v is None or v["digest"] == new[i]["digest"] for i, v in enumerate(old)):
            # First publication interrupted before a pair existed. Complete only
            # the fully verified new pair; never invent a previous rollback pair.
            old = [None, None]
        else:
            raise PromotionError("Existing mutable tags are incomplete; no safe recovery pair")
    try:
        for image, version in zip(images, new):
            tag(image, target, version["digest"], run)
        current = [inspect(f"{image}:{target}", run, require_index=True) for image in images]
        if [v["digest"] for v in current] != [v["digest"] for v in new]:
            raise PromotionError("Published pair differs from the validated digests")
    except (PromotionError, subprocess.TimeoutExpired, OSError):
        if not matching(old):
            raise PromotionError("Promotion failed and rollback is incomplete; deploy/retention must remain blocked") from None
        try:
            protect_pair(repository, old, target, run=run)
        except (PromotionError, subprocess.TimeoutExpired, OSError):
            raise PromotionError("Promotion failed and rollback is incomplete; deploy/retention must remain blocked") from None
        raise PromotionError("Promotion failed; previous service digests restored") from None
    return new


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--backend-sha", default="")
    parser.add_argument("--frontend-sha", default="")
    parser.add_argument("--tag", choices=["latest", "production"], required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,38}/(?!\.{1,2}$)[A-Za-z0-9_.-]+", args.repository):
        parser.error("Invalid repository")
    started = time.monotonic()
    report = {"result": "failure", "rollback": "not_needed", "target": args.tag}
    try:
        pair = promote(
            args.repository,
            args.sha,
            args.tag,
            report=report,
            backend_sha=args.backend_sha or None,
            frontend_sha=args.frontend_sha or None,
        )
        report["result"] = "success"
        if os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
                for service, value in zip(("backend", "frontend"), pair):
                    stream.write(f"{service}=ghcr.io/{args.repository.lower()}-{service}@{value['digest']}\n")
    except (PromotionError, ValueError, subprocess.TimeoutExpired, OSError) as error:
        if isinstance(error, PromotionError):
            report["rollback"] = "success" if "restored" in str(error) else "failure" if "rollback is incomplete" in str(error) else "not_started"
        raise SystemExit(str(error) if isinstance(error, (PromotionError, ValueError)) else "Docker registry operation failed") from None
    finally:
        report["seconds"] = round(time.monotonic() - started, 3)
        if os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
                stream.write("report=" + json.dumps(report) + "\n")

    print(f"Both {args.tag} references verified for commit {args.sha}")


if __name__ == "__main__":
    main()
