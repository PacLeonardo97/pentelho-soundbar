#!/usr/bin/env python3
"""Verify service indexes before updating mutable deployment tags."""
import argparse
import json
import re
from pathlib import Path


def verify(indexes, sha):
    expected = [sha, sha] if isinstance(sha, str) else list(sha)
    if len(expected) != len(indexes):
        raise ValueError("Expected one commit SHA per service index")
    for index, target_sha in zip(indexes, expected):
        if not re.fullmatch(r"[0-9a-f]{40}", target_sha):
            raise ValueError("Expected a full commit SHA")
        if index.get("annotations", {}).get("org.opencontainers.image.revision") != target_sha:
            raise ValueError("Image index revision differs from publication SHA")
        platforms = [entry.get("platform", {}) for entry in index["manifests"]]
        architectures = [p["architecture"] for p in platforms if p.get("os") == "linux"]
        if sorted(architectures) != ["amd64", "arm64"]:
            raise ValueError("Each image must contain exactly one AMD64 and one ARM64 manifest")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sha", default="")
    parser.add_argument("--backend-sha", default="")
    parser.add_argument("--frontend-sha", default="")
    parser.add_argument("indexes", type=Path, nargs=2)
    args = parser.parse_args()
    backend_sha = args.backend_sha or args.sha
    frontend_sha = args.frontend_sha or args.sha
    verify([json.loads(p.read_text()) for p in args.indexes], [backend_sha, frontend_sha])
    print("Both service indexes match their expected SHA and AMD64/ARM64 platforms")


if __name__ == "__main__":
    main()
