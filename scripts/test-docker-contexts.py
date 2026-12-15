#!/usr/bin/env python3
"""Probe the actual BuildKit context filters with harmless fixture files."""
import argparse
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
COMMON_FORBIDDEN = [".git/config", ".aws/credentials", ".codex/private", ".env", "apps/server-rust/.env", "apps/server-rust/.venv/site.py", "apps/server-rust/target/debug/binary", "apps/server-rust/data/models/model.bin", "apps/web/.env", "apps/web/node_modules/dependency/index.js", "apps/web/dist/index.html"]
INPUTS = {
    "backend": ["apps/server-rust/Cargo.toml", "apps/server-rust/Cargo.lock", "apps/server-rust/rust-toolchain.toml", "apps/server-rust/src/main.rs", "apps/server-rust/src/domain/voice/engine/contracts.rs", "apps/server-rust/migrations/001_initial.sql", "apps/server-rust/assets/bot-avatar.png", "apps/server-rust/native/voice/CMakeLists.txt", "scripts/setup-native-voice.sh", "scripts/prepare-native-voice-runtime.sh"],
    "frontend": ["package.json", "package-lock.json", "mise.toml", "apps/server-rust/package.json", "apps/web/package.json", "apps/web/src/main.tsx", "apps/web/nginx.conf", "apps/web/public/icon.svg", "packages/shared/package.json", "packages/shared/src/index.ts", "packages/code-style/package.json", "scripts/toolchain.sh", "scripts/prepare-hooks.mjs"],
}


def probe(service):
    dockerfile = ROOT / ("apps/server-rust/Dockerfile" if service == "backend" else "apps/web/Dockerfile")
    forbidden = COMMON_FORBIDDEN + (["apps/web/src/main.tsx", "scripts/unrelated.sh"] if service == "backend" else ["apps/server-rust/src/main.rs", "apps/web/tests/test.tsx", "scripts/unrelated.sh"])
    with tempfile.TemporaryDirectory(prefix="soundbot-context-") as temp:
        directory = Path(temp)
        for name in INPUTS[service] + forbidden:
            path = directory / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("Harmless context-filter fixture\n")
        (directory / "Dockerfile").write_text("FROM scratch\nCOPY . /context/\n")
        (directory / "Dockerfile.dockerignore").write_text(dockerfile.with_name("Dockerfile.dockerignore").read_text())
        archive = directory / "output.tar"
        subprocess.run(["docker", "buildx", "build", "--progress=quiet", "--output", f"type=tar,dest={archive}", str(directory)], check=True, timeout=180, env={**os.environ, "BUILDX_GIT_INFO": "false"})
        with tarfile.open(archive) as result:
            names = {member.name.removeprefix("./").removeprefix("context/") for member in result if member.isfile()}
        missing = set(INPUTS[service]) - names
        leaked = set(forbidden) & names
        if missing or leaked:
            raise RuntimeError(f"{service}: missing={sorted(missing)} forbidden={sorted(leaked)}")
        print(f"{service}: {len(INPUTS[service])} required inputs included; {len(forbidden)} forbidden inputs excluded")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--service", choices=["backend", "frontend"])
    args = parser.parse_args()
    for selected in [args.service] if args.service else INPUTS:
        probe(selected)
