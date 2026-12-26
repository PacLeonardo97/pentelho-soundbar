#!/usr/bin/env python3
"""Check Cargo ownership and lexical Rust media boundaries without new tooling.

This is an architectural tripwire, not a semantic proof. Production migration
debt is frozen by token fingerprints and must be deleted with its implementation.
Comments, strings, test modules and import aliases are handled explicitly.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BACKENDS = {"librqbit", "webrtc", "rtc", "rtp", "rtcp", "opus", "ffmpeg-next", "ffmpeg-sidecar"}
NETWORK_OWNERS = {
    "src/main.rs",  # Application HTTP listener.
    "src/infrastructure/teamspeak/protocol/connection.rs",  # TeamSpeak wire protocol.
    "src/infrastructure/hardware/capabilities/detection.rs",  # Explicit host socket probes.
}
HOST_AGENT_OWNERS = {
    "src/host_agent/docker.rs",  # Isolated Host Agent Docker CLI operations.
    "src/host_agent/system.rs",  # Isolated Host Agent system probes (df/ip/ifconfig).
}
VOICE_PROVIDER_OWNERS = {
    "src/domain/voice/bootstrap.rs",  # Explicit native Vosk/Piper runtime setup and validation.
    "src/domain/voice/vosk.rs",  # Application-owned offline Vosk STT runner.
    "src/domain/voice/tts.rs",  # Application-owned local Piper / eSpeak NG TTS runner.
    "src/domain/voice/worker_ipc.rs",  # Application-owned isolated voice provider IPC supervisor.
}


def tokens(source: str) -> list[str]:
    """Lex nested comments and Rust quoted/raw strings before inspecting code."""
    out = []
    i = 0
    while i < len(source):
        if source[i].isspace():
            i += 1
        elif source.startswith("//", i):
            end = source.find("\n", i)
            i = len(source) if end < 0 else end
        elif source.startswith("/*", i):
            depth = 1
            i += 2
            while depth and i < len(source):
                if source.startswith("/*", i):
                    depth += 1
                    i += 2
                elif source.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
            if depth:
                raise ValueError("unterminated Rust comment")
        elif match := re.match(r'(?:br|cr|r)(#*)"', source[i:]):
            end_marker = '"' + match[1]
            end = source.find(end_marker, i + len(match[0]))
            if end < 0:
                raise ValueError("unterminated raw Rust string")
            end += len(end_marker)
            out.append(source[i:end])
            i = end
        elif source[i] == '"' or source.startswith(('b"', 'c"'), i):
            start = i
            i += 1 if source[i] == '"' else 2
            while i < len(source):
                if source[i] == "\\":
                    i += 2
                elif source[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
            else:
                raise ValueError("unterminated Rust string")
            out.append(source[start:i])
        elif match := re.match(r"(?:b)?'(?:\\.|[^'\\\n])'", source[i:]):
            out.append(match[0])
            i += len(match[0])
        elif match := re.match(r"[A-Za-z_][A-Za-z_0-9]*|[0-9]+|::|->|=>|\.\.=|\.\.|[^\s]", source[i:]):
            out.append(match[0])
            i += len(match[0])
        else:
            raise ValueError("unrecognized Rust token")
    return out


def production(code: list[str]) -> list[str]:
    """Remove cfg(test) items while retaining all other production tokens."""
    out = []
    i = 0
    marker = ["#", "[", "cfg", "(", "test", ")", "]"]
    while i < len(code):
        if code[i:i + len(marker)] != marker:
            out.append(code[i])
            i += 1
            continue
        i += len(marker)
        depth = 0
        opened = False
        while i < len(code):
            t = code[i]
            i += 1
            if t == "{":
                depth += 1
                opened = True
            elif t == "}":
                depth -= 1
                if opened and depth == 0:
                    break
            elif t == ";" and not opened:
                break
    return out


def fingerprint(code: list[str]) -> str:
    return hashlib.sha256(json.dumps(code, separators=(",", ":")).encode()).hexdigest()


def import_paths(tree: list[str], prefix: tuple[str, ...] = ()) -> list[tuple[str, ...]]:
    """Expand grouped Rust use trees, retaining the original crate before aliases."""
    branches = []
    start = depth = 0
    for i, token in enumerate(tree + [","]):
        if token == "{":
            depth += 1
        elif token == "}":
            depth -= 1
        elif token == "," and depth == 0:
            branch = tree[start:i]
            start = i + 1
            if "{" in branch:
                opening = branch.index("{")
                head = tuple(t for t in branch[:opening] if t != "::")
                branches.extend(import_paths(branch[opening + 1:-1], prefix + head))
            else:
                branches.append(prefix + tuple(t for t in branch if t != "::"))
    return branches


def inspect_source(source: str, path: str) -> tuple[set[str], str]:
    code = production(tokens(source))
    rules = set()
    command_names = {"Command"}
    socket_names = {"TcpListener", "UdpSocket"}
    import_tokens = set()
    library_aliases = set()
    for i, t in enumerate(code):
        if t != "use":
            continue
        end = code.index(";", i)
        import_tokens.update(range(i, end + 1))
        for path_parts in import_paths(code[i + 1:end]):
            if path_parts and path_parts[0] in BACKENDS:
                rules.add("backend-api")
            if path_parts and path_parts[0] == "streamforge_rs":
                library_aliases.add(path_parts[-1])
    # Resolve renamed primitive imports; do not rely on particular variable names.
    for i, t in enumerate(code):
        if t == "as" and i and i + 1 < len(code):
            if code[i - 1] in command_names:
                command_names.add(code[i + 1])
            if code[i - 1] in socket_names:
                socket_names.add(code[i + 1])
        if i not in import_tokens and t in BACKENDS and t not in library_aliases and code[i + 1:i + 2] == ["::"]:
            # streamforge_rs::webrtc and its equivalent imported module are public APIs.
            if i < 2 or code[i - 2:i] != ["streamforge_rs", "::"]:
                rules.add("backend-api")
        if t == "use" and i + 1 < len(code) and code[i + 1] in BACKENDS:
            rules.add("backend-api")
        if t in command_names and code[i + 1:i + 4] == ["::", "new", "("]:
            executable = code[i + 4] if i + 4 < len(code) else ""
            if path in VOICE_PROVIDER_OWNERS or path in HOST_AGENT_OWNERS:
                if executable in {'"ffmpeg"', '"ffprobe"'}:
                    rules.add("media-process")
            elif executable not in {'"yt-dlp"', '"curl"'}:
                rules.add("media-process")
        if t in socket_names and code[i + 1:i + 4] == ["::", "bind", "("]:
            if path not in NETWORK_OWNERS:
                rules.add("media-socket")
        if t in {'"Content-Range"', '"content-range"', '"Accept-Ranges"', '"accept-ranges"', "CONTENT_RANGE", "ACCEPT_RANGES"}:
            rules.add("range-server")
        # RTP fixed fields written independently of names. Read-only inspection
        # via public Packet is allowed; protocol-specific packet fields stay in TS.
        if t == "copy_from_slice" and path.startswith("src/domain/"):
            nearby = code[max(0, i - 9):i]
            if any(nearby[j:j + 3] in (["2", "..", "4"], ["4", "..", "8"], ["8", "..", "12"]) for j in range(len(nearby) - 2)):
                rules.add("rtp-rewrite")
        if path.startswith("src/domain/audio/") and t in {
            'b"OggS"', 'b"OpusHead"', 'b"OpusTags"',
            '"OggS"', '"OpusHead"', '"OpusTags"',
        }:
            rules.add("ogg-framing")
        if t == "fn" and i + 1 < len(code) and re.search(r"(?:parse_range|normalize_btih|decode_base32|legacy.*fallback)", code[i + 1]):
            rules.add("legacy-mechanism")
    return rules, fingerprint(code)


def manifest_errors(manifest: dict, debt: dict) -> list[str]:
    errors = []
    tables = [manifest.get("dependencies", {}), manifest.get("build-dependencies", {})]
    tables += [v.get(kind, {}) for v in manifest.get("target", {}).values() for kind in ("dependencies", "build-dependencies")]
    actual = set()
    for table in tables:
        for alias, value in table.items():
            package = value.get("package", alias) if isinstance(value, dict) else alias
            if package in BACKENDS:
                actual.add(package)
    expected = set(debt.get("dependencies", {}))
    for package, exception in debt.get("dependencies", {}).items():
        if not exception.get("reason") or not exception.get("remove_when"):
            errors.append(f"undocumented direct dependency migration debt: {package}")
    for package in sorted(actual - expected):
        errors.append(f"unjustified direct production media dependency: {package}")
    for package in sorted(expected - actual):
        errors.append(f"remove stale dependency migration debt: {package}")
    sf = manifest.get("dependencies", {}).get("streamforge-rs", {})
    if not isinstance(sf, dict) or sf.get("version") != "=0.4.1" or sf.get("default-features") is not False:
        errors.append("Streamforge must use an explicit exact version and default-features=false")
    if isinstance(sf, dict) and ("git" in sf or "path" in sf):
        errors.append("published integration must not use mutable Git or machine-local paths")
    return errors


def check(root: Path, metadata: bool = False) -> list[str]:
    backend = root / "apps/server-rust"
    debt = json.loads((root / "scripts/media-migration-debt.json").read_text())
    errors = manifest_errors(tomllib.loads((backend / "Cargo.toml").read_text()), debt)
    seen = set()
    for path in sorted((backend / "src").rglob("*.rs")):
        relative = path.relative_to(backend).as_posix()
        # These files are only referenced by cfg(test) declarations; reject any
        # production module declaration that starts including one of them.
        if path.name.endswith("_tests.rs"):
            continue
        source = path.read_text()
        rules, digest = inspect_source(source, relative)
        code = production(tokens(source))
        if any(t.endswith('_tests.rs"') for t in code):
            errors.append(f"{relative}: test-only source included in production")
        if any(t == "mod" and i + 1 < len(code) and code[i + 1].endswith("_tests") for i, t in enumerate(code)):
            errors.append(f"{relative}: test-only module included in production")
        exception = debt.get("sources", {}).get(relative)
        if exception:
            seen.add(relative)
            if not exception.get("reason") or not exception.get("remove_when"):
                errors.append(f"{relative}: undocumented migration debt")
            if digest != exception["sha256"] or rules != set(exception["rules"]):
                errors.append(f"{relative}: frozen media implementation changed; migrate or review debt explicitly")
        elif rules:
            errors.append(f"{relative}: duplicated media infrastructure: {', '.join(sorted(rules))}")
    for stale in set(debt.get("sources", {})) - seen:
        errors.append(f"remove stale source migration debt: {stale}")
    # Registration must stay exhaustive. Nested Rust tests are not autodiscovered.
    regression = backend / "tests/regression"
    index = (regression / "mod.rs").read_text()
    registered = re.findall(r'#\[path\s*=\s*"([^"]+)"\]', index)
    files = {p.name for p in regression.glob("*.rs") if p.name != "mod.rs"}
    if files != set(registered) or len(registered) != len(set(registered)):
        errors.append("regression discovery is incomplete or duplicated")
    manifest = tomllib.loads((backend / "Cargo.toml").read_text())
    if not any(t.get("name") == "regression" and t.get("path") == "tests/regression/mod.rs" for t in manifest.get("test", [])):
        errors.append("Cargo does not discover the permanent regression target")
    for name in files:
        code = tokens((regression / name).read_text())
        ignored = any(code[i:i + 3] == ["#", "[", "ignore"] for i in range(len(code)))
        if "cfg_attr" in code and "ignore" in code:
            ignored = True
        if ignored:
            errors.append(f"ignored permanent regression: {name}")
        has_test = any(code[i:i + 3] == ["#", "[", "test"] or code[i:i + 5] == ["#", "[", "tokio", "::", "test"] for i in range(len(code)))
        if not has_test:
            errors.append(f"permanent regression contains no test: {name}")
    if metadata:
        data = json.loads(subprocess.check_output([
            "cargo", "metadata", "--manifest-path", str(backend / "Cargo.toml"),
            "--format-version", "1", "--no-deps", "--locked", "--offline",
        ], text=True))
        package = next(p for p in data["packages"] if p["name"] == "soundbot-server")
        direct = {d.get("rename") or d["name"] for d in package["dependencies"] if d["kind"] is None}
        if "webrtc" in direct or "rtc" in direct:
            errors.append("backend WebRTC types leaked into normal dependency metadata")
        # Avoid downloading inactive Windows/macOS dependencies in a cold ARM CI
        # job solely for metadata. Earlier locked check/test gates validate graph
        # consistency; the lock records the exact resolved source identity.
        locked = tomllib.loads((backend / "Cargo.lock").read_text())
        selected = [p for p in locked["package"] if p["name"] == "streamforge-rs"]
        if len(selected) != 1 or selected[0].get("source") != "registry+https://github.com/rust-lang/crates.io-index" or selected[0]["version"] != "0.4.1":
            errors.append("resolved Streamforge source is not the pinned published package")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--metadata", action="store_true")
    args = parser.parse_args()
    errors = check(args.root, args.metadata)
    for error in errors:
        print(f"ERROR: {error}", file=sys.stderr)
    if errors:
        return 1
    print("Media boundary checks passed; documented migration debt remains, not migration certification.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
