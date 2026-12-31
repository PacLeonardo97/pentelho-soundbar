#!/usr/bin/env python3
"""Classify changed files via git diff for selective CI and CD execution.

Conservative by design: shared, unknown, or unreadable diffs always fall back
to full validation / full deployment. Stdlib only.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

CI_JOBS = ("backend", "frontend", "python", "cpp", "e2e", "containers", "toolchains")

DOC_PREFIXES = ("docs/", ".vscode/", ".lovable/", ".figma/", ".agents/")
DOC_EXACT = {
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    ".gitignore",
    ".editorconfig",
    ".prettierignore",
    ".github/CODEOWNERS",
}

CI_FULL_EXACT = {
    "package.json",
    "package-lock.json",
    "mise.toml",
    "turbo.json",
    "eslint.config.mjs",
    "prettier.config.mjs",
    "tsconfig.json",
    "tsconfig.eslint.json",
    "Makefile",
    "scripts/toolchain.sh",
    "scripts/run-tests.sh",
    "scripts/check-toolchains.py",
    "scripts/classify-changes.py",
    ".github/workflows/ci.yml",
    ".github/workflows/ci-artifacts.yml",
    ".github/workflows/ci-quality-dashboard.yml",
}
CI_FULL_PREFIXES = (
    "packages/shared/",
    "packages/code-style/",
    "packages/code-quality/",
    ".github/actions/setup-node/",
    ".github/actions/setup-rust/",
    ".github/actions/setup-python/",
    ".cargo/",
)

CD_NON_RUNTIME_EXACT = {
    "mise.toml",
    "eslint.config.mjs",
    "prettier.config.mjs",
    "Makefile",
    "apps/web/playwright.config.ts",
    "scripts/classify-changes.py",
    "scripts/run-tests.sh",
    "scripts/check-toolchains.py",
    "scripts/toolchain.sh",
    "scripts/e2e-backend-manifest.mjs",
    "scripts/prepare-e2e-backend.mjs",
    "scripts/verify-e2e-coverage-matrix.mjs",
    "scripts/generate-openapi-types.mjs",
    "scripts/notion-sync.py",
    "scripts/check-media-boundaries.py",
    "scripts/test-docker-contexts.py",
    "scripts/prepare-hooks.mjs",
    "scripts/dev-backend.sh",
    "scripts/ghcr-retention.py",
    "scripts/authorize-production.py",
    "scripts/cd-report.py",
    "scripts/image-size-report.py",
    "scripts/list-orphan-sounds.py",
    "scripts/media-migration-debt.json",
    ".github/workflows/notion-sync.yml",
    ".github/workflows/ghcr-retention.yml",
    ".github/workflows/maintenance-ghcr.yml",
}
CD_NON_RUNTIME_PREFIXES = (
    "apps/web/tests/",
    "packages/code-quality/",
    "packages/code-style/",
    "scripts/tests/",
    "scripts/diagnostics/",
    ".github/workflows/ci",
    ".github/actions/",
    ".husky/",
)
CD_BOTH_EXACT = {
    "docker-compose.yml",
    "docker-compose.yaml",
    ".dockerignore",
    ".env.example",
    ".github/workflows/deploy.yml",
    ".github/workflows/cd.yml",
    "scripts/deploy-production.py",
    "scripts/cd-ssh.py",
    "scripts/smoke-container-images.py",
    "scripts/verify-image-pair.py",
    "scripts/promote-image-pair.py",
}
CD_BOTH_PREFIXES = ("packages/shared/",)
CD_FRONTEND_EXACT = {
    "package.json",
    "package-lock.json",
    "turbo.json",
    "tsconfig.json",
    "tsconfig.eslint.json",
}
CD_BACKEND_EXACT = {
    "scripts/setup-native-voice.sh",
    "scripts/prepare-native-voice-runtime.sh",
}
CD_BACKEND_PREFIXES = (".cargo/",)


def is_doc_only(path: str) -> bool:
    return (
        path.endswith(".md")
        or path in DOC_EXACT
        or any(path.startswith(prefix) for prefix in DOC_PREFIXES)
    )


def git_changed_files(base: str, head: str) -> list[str] | None:
    if not base or not head:
        return None
    result = subprocess.run(
        ["git", "diff", "--name-only", f"{base}...{head}"],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        return None
    return [line.strip() for line in result.stdout.splitlines() if line.strip()]


def classify_ci(files: list[str] | None, *, force_full: bool = False) -> dict[str, str]:
    if force_full or files is None:
        reason = "manual_or_forced_full" if force_full else "diff_unavailable_fallback_full"
        return {"full": "true", **{j: "true" for j in CI_JOBS}, "reason": reason}

    if not files:
        return {"full": "false", **{j: "false" for j in CI_JOBS}, "reason": "no_changed_files"}

    selected = {j: False for j in CI_JOBS}
    full = False
    reasons: list[str] = []

    for path in files:
        if is_doc_only(path):
            continue

        if path in CI_FULL_EXACT or any(path.startswith(p) for p in CI_FULL_PREFIXES):
            full = True
            reasons.append(f"shared:{path}")
            continue

        if path.startswith("apps/server-rust/"):
            selected["backend"] = True
            selected["e2e"] = True
            selected["python"] = True
            if path.startswith("apps/server-rust/native/"):
                selected["cpp"] = True
            if "Dockerfile" in path or "docker-compose" in path:
                selected["containers"] = True
            continue

        if path.startswith("apps/web/"):
            selected["frontend"] = True
            selected["e2e"] = True
            if "Dockerfile" in path or "nginx" in path:
                selected["containers"] = True
                selected["python"] = True
            continue

        if path.startswith("scripts/"):
            selected["python"] = True
            lower = path.lower()
            if any(
                k in lower
                for k in (
                    "container",
                    "image",
                    "ghcr",
                    "cd-",
                    "deploy",
                    "authorize",
                    "docker",
                    "native-voice",
                )
            ):
                selected["containers"] = True
            if "e2e" in lower:
                selected["e2e"] = True
            if "toolchain" in lower:
                selected["toolchains"] = True
            if any(k in lower for k in ("native-voice", "media-boundaries")):
                selected["backend"] = True
            continue

        if path == ".github/workflows/ci-rust.yml" or path.startswith(
            ".github/actions/setup-native-voice/"
        ):
            selected["backend"] = True
            selected["python"] = True
            continue

        if path == ".github/workflows/ci-frontend.yml":
            selected["frontend"] = True
            continue

        if path == ".github/workflows/ci-python.yml" or path == ".github/workflows/notion-sync.yml":
            selected["python"] = True
            continue

        if path == ".github/workflows/ci-cpp.yml" or path.startswith(
            ".github/actions/setup-cppcheck/"
        ):
            selected["cpp"] = True
            continue

        if path == ".github/workflows/ci-e2e.yml":
            selected["e2e"] = True
            continue

        if path in (
            ".github/workflows/ci-containers.yml",
            "docker-compose.yml",
            "docker-compose.yaml",
            ".dockerignore",
        ):
            selected["containers"] = True
            continue

        if path == ".github/workflows/ci-toolchains.yml":
            selected["toolchains"] = True
            continue

        if path in (
            ".github/workflows/deploy.yml",
            ".github/workflows/cd.yml",
            ".github/workflows/ghcr-retention.yml",
            ".github/workflows/maintenance-ghcr.yml",
        ):
            selected["python"] = True
            selected["containers"] = True
            continue

        # Unknown / unclassified file: fall back safely to full CI.
        full = True
        reasons.append(f"unclassified:{path}")

    if full:
        return {
            "full": "true",
            **{j: "true" for j in CI_JOBS},
            "reason": ",".join(reasons[:3]) or "full",
        }

    active = [j for j in CI_JOBS if selected[j]]
    reason = ",".join(active) if active else "docs_only"
    return {
        "full": "false",
        **{j: "true" if selected[j] else "false" for j in CI_JOBS},
        "reason": reason,
    }


def classify_cd_files(files: list[str] | None) -> tuple[bool, bool, str]:
    """Return (affects_backend, affects_frontend, reason) for a file list."""
    if files is None:
        return True, True, "diff_unavailable_fallback_both"
    if not files:
        return False, False, "no_changed_files"

    backend = False
    frontend = False
    reasons: list[str] = []

    for path in files:
        if is_doc_only(path):
            continue
        if path in CD_NON_RUNTIME_EXACT or any(path.startswith(p) for p in CD_NON_RUNTIME_PREFIXES):
            continue
        if path in CD_BOTH_EXACT or any(path.startswith(p) for p in CD_BOTH_PREFIXES):
            backend = True
            frontend = True
            reasons.append(f"shared:{path}")
            continue
        if path.startswith("apps/server-rust/") or path in CD_BACKEND_EXACT or any(
            path.startswith(p) for p in CD_BACKEND_PREFIXES
        ):
            backend = True
            continue
        if path.startswith("apps/web/") or path in CD_FRONTEND_EXACT:
            frontend = True
            continue
        # Unknown path: fail safe and deploy both services.
        backend = True
        frontend = True
        reasons.append(f"unclassified:{path}")

    if not reasons:
        if backend and frontend:
            reasons.append("backend,frontend")
        elif backend:
            reasons.append("backend_only")
        elif frontend:
            reasons.append("frontend_only")
        else:
            reasons.append("non_runtime_only")
    return backend, frontend, ",".join(reasons[:3])


CD_SERVICE_DOCKERFILES = {
    "backend": "apps/server-rust/Dockerfile",
    "frontend": "apps/web/Dockerfile",
}
CD_ARCH_RUNNERS = (
    ("amd64", "ubuntu-24.04"),
    ("arm64", "ubuntu-24.04-arm"),
)


def build_cd_matrix(services: list[str]) -> list[dict[str, str]]:
    return [
        {
            "service": service,
            "arch": arch,
            "runner": runner,
            "dockerfile": CD_SERVICE_DOCKERFILES[service],
        }
        for service in services
        for arch, runner in CD_ARCH_RUNNERS
    ]


def classify_cd(
    *,
    backend_files: list[str] | None,
    frontend_files: list[str] | None,
    force_both: bool = False,
    diverged: bool = False,
) -> dict[str, str]:
    if force_both or diverged:
        services = ["backend", "frontend"]
        reason = "forced_both" if force_both else "production_state_diverged_fallback_both"
        return {
            "deploy_backend": "true",
            "deploy_frontend": "true",
            "services_json": json.dumps(services, separators=(",", ":")),
            "build_matrix": json.dumps(build_cd_matrix(services), separators=(",", ":")),
            "reason": reason,
        }

    b_from_b, f_from_b, r_b = classify_cd_files(backend_files)
    b_from_f, f_from_f, r_f = classify_cd_files(frontend_files)
    deploy_backend = b_from_b or b_from_f
    deploy_frontend = f_from_b or f_from_f

    services = []
    if deploy_backend:
        services.append("backend")
    if deploy_frontend:
        services.append("frontend")

    reason = r_b if r_b == r_f else f"backend:{r_b};frontend:{r_f}"
    return {
        "deploy_backend": "true" if deploy_backend else "false",
        "deploy_frontend": "true" if deploy_frontend else "false",
        "services_json": json.dumps(services, separators=(",", ":")),
        "build_matrix": json.dumps(build_cd_matrix(services), separators=(",", ":")),
        "reason": reason,
    }


def write_outputs(outputs: dict[str, str]) -> None:
    github_output = os.environ.get("GITHUB_OUTPUT")
    if github_output:
        with Path(github_output).open("a", encoding="utf-8") as stream:
            for key, value in outputs.items():
                stream.write(f"{key}={value}\n")
    print(json.dumps(outputs, indent=2))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("ci", "cd"), required=True)
    parser.add_argument("--base", default="")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--backend-base", default="")
    parser.add_argument("--frontend-base", default="")
    parser.add_argument("--force-full", action="store_true")
    parser.add_argument("--diverged", action="store_true")
    parser.add_argument("--files", nargs="*", default=None)
    args = parser.parse_args(argv)

    if args.mode == "ci":
        files = args.files if args.files is not None else git_changed_files(args.base, args.head)
        write_outputs(classify_ci(files, force_full=args.force_full))
        return 0

    if args.files is not None:
        b_files = args.files
        f_files = args.files
    else:
        b_files = git_changed_files(args.backend_base, args.head)
        f_files = git_changed_files(args.frontend_base, args.head)
    write_outputs(
        classify_cd(
            backend_files=b_files,
            frontend_files=f_files,
            force_both=args.force_full,
            diverged=args.diverged,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
