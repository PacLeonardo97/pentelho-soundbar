#!/usr/bin/env python3
"""Promote matching GHCR indexes; compensate a partial mutable-tag update."""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import subprocess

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
            immutable = reference.rsplit(":", 1)[0] + "@" + value["digest"]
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


def promote(repository, sha, target, *, run=subprocess.run):
    images = [f"ghcr.io/{repository.lower()}-{service}" for service in ("backend", "frontend")]
    new = [inspect(f"{image}:{sha}", run, require_index=True) for image in images]
    verifier.verify(new, sha)
    old = [inspect(f"{image}:{target}", run, optional=True) for image in images]
    if (old[0] is None) != (old[1] is None):
        raise PromotionError("Existing mutable tags are incomplete; repair the pair before promotion")
    # Resolve immutable digests before changing either service. No registry has a
    # cross-package tag transaction; rollback is best effort and failures are fatal.
    try:
        for image, version in zip(images, new):
            tag(image, target, version["digest"], run)
        current = [inspect(f"{image}:{target}", run) for image in images]
        if [v["digest"] for v in current] != [v["digest"] for v in new]:
            raise PromotionError("Published pair differs from the validated digests")
    except (PromotionError, subprocess.TimeoutExpired, OSError):
        rollback_failed = False
        for image, previous in zip(images, old):
            if previous is None:
                rollback_failed = True
                continue
            try:
                tag(image, target, previous["digest"], run)
            except (PromotionError, subprocess.TimeoutExpired, OSError):
                rollback_failed = True
        if rollback_failed:
            raise PromotionError("Promotion failed and rollback is incomplete; deploy/retention must remain blocked") from None
        raise PromotionError("Promotion failed; previous service digests restored") from None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--tag", choices=["latest", "production"], required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,38}/(?!\.{1,2}$)[A-Za-z0-9_.-]+", args.repository):
        parser.error("Invalid repository")
    try:
        promote(args.repository, args.sha, args.tag)
    except (PromotionError, ValueError, subprocess.TimeoutExpired, OSError) as error:
        raise SystemExit(str(error) if isinstance(error, (PromotionError, ValueError)) else "Docker registry operation failed") from None
    print(f"Both {args.tag} references verified for commit {args.sha}")


if __name__ == "__main__":
    main()
