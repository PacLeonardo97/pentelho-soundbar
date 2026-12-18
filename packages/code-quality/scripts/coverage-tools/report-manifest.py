"""Create and verify integrity manifests for quality reports."""

import argparse
import hashlib
import json
import re
from pathlib import Path


REPORT_NAMES = frozenset({
    "frontend.lcov",
    "rust.lcov",
    "python.xml",
    "cppcheck.xml",
})

SCHEMA_VERSION = 1


def identity(args):
    if not re.fullmatch(r"[0-9a-f]{40}", args.sha):
        raise ValueError("Invalid commit SHA")

    if not (
        args.ref == "refs/heads/main"
        or re.fullmatch(r"refs/pull/[1-9][0-9]*/merge", args.ref)
        or re.fullmatch(r"refs/heads/gh-readonly-queue/main/.+", args.ref)
    ):
        raise ValueError("Unauthorized quality report ref")

    if not re.fullmatch(
        r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+",
        args.repository,
    ):
        raise ValueError("Invalid repository")

    if args.run_id < 1 or args.run_attempt < 1:
        raise ValueError("Invalid workflow execution")

    return {
        "schema_version": SCHEMA_VERSION,
        "repository": args.repository,
        "ref": args.ref,
        "sha": args.sha,
        "run_id": args.run_id,
        "run_attempt": args.run_attempt,
    }


def report_metadata(directory, names):
    if not names or len(names) != len(set(names)):
        raise ValueError("Missing or duplicate report names")

    if not set(names).issubset(REPORT_NAMES):
        raise ValueError("Unexpected report name")

    directory = directory.resolve()
    result = {}

    for name in sorted(names):
        path = directory / name

        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Invalid or missing report: {name}")

        data = path.read_bytes()

        if not data:
            raise ValueError(f"Empty report: {name}")

        result[name] = {
            "size": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
        }

    return result


def expected_manifest(args):
    result = identity(args)
    result["reports"] = report_metadata(
        args.directory,
        args.reports,
    )
    return result


def create(args):
    manifest = expected_manifest(args)

    with args.manifest.open("x", encoding="utf-8") as output:
        json.dump(manifest, output, indent=2, sort_keys=True)
        output.write("\n")

    print(f"Manifest created: {args.manifest}")


def verify(args):
    expected = expected_manifest(args)

    if args.manifest.is_symlink():
        raise ValueError("Manifest must not be a symlink")

    actual = json.loads(
        args.manifest.read_text(encoding="utf-8")
    )

    if actual != expected:
        raise ValueError("Manifest integrity or identity mismatch")

    print(
        f"Manifest verified: {len(expected['reports'])} reports"
    )


def main():
    parser = argparse.ArgumentParser()

    parser.add_argument("operation", choices=("create", "verify"))
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--ref", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--run-id", type=int, required=True)
    parser.add_argument("--run-attempt", type=int, required=True)
    parser.add_argument("--reports", nargs="+", required=True)

    args = parser.parse_args()

    try:
        if args.operation == "create":
            create(args)
        else:
            verify(args)
    except (ValueError, OSError) as error:
        parser.exit(1, f"ERROR: {error}\n")


if __name__ == "__main__":
    main()
