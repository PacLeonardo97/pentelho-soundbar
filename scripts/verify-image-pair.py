#!/usr/bin/env python3
"""Verify service indexes before updating mutable deployment tags."""
import argparse
import json
import re
from pathlib import Path


def verify(indexes, sha):
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("Expected a full commit SHA")
    for index in indexes:
        if index.get("annotations", {}).get("org.opencontainers.image.revision") != sha:
            raise ValueError("Image index revision differs from publication SHA")
        platforms = [entry.get("platform", {}) for entry in index["manifests"]]
        architectures = [p["architecture"] for p in platforms if p.get("os") == "linux"]
        if sorted(architectures) != ["amd64", "arm64"]:
            raise ValueError("Each image must contain exactly one AMD64 and one ARM64 manifest")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sha", required=True)
    parser.add_argument("indexes", type=Path, nargs=2)
    args = parser.parse_args()
    verify([json.loads(p.read_text()) for p in args.indexes], args.sha)
    print("Both service indexes match the SHA and AMD64/ARM64 platforms")


if __name__ == "__main__":
    main()
