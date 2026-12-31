from pathlib import Path
import os
import re
import stat
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/setup-native-voice.sh"
PIPER_REV = "f75591b90419460f8ae6414389ebe313b6cfbe73"

PLATFORMS = [
    ("Linux", "aarch64"),
    ("Linux", "x86_64"),
    ("Darwin", "arm64"),
    ("Darwin", "x86_64"),
]


def write_executable(path: Path, content: str) -> None:
    path.write_text(content, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def build_shim_bin(shim_dir: Path, log_file: Path) -> None:
    """Create platform-agnostic offline shims for uname/git/curl/cmake/patch/unzip/sha256sum."""
    write_executable(
        shim_dir / "uname",
        """#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
    -s) echo "${SHIM_UNAME_S:?SHIM_UNAME_S required}" ;;
    -m) echo "${SHIM_UNAME_M:?SHIM_UNAME_M required}" ;;
    *) echo "${SHIM_UNAME_S:?SHIM_UNAME_S required}" ;;
esac
""",
    )
    write_executable(
        shim_dir / "sha256sum",
        """#!/usr/bin/env bash
set -euo pipefail
target="$1"
content="$(cat "$target" 2>/dev/null || true)"
if [[ "$content" == *"CORRUPT_CONTENT"* ]]; then
    echo "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef  $target"
    exit 0
fi
case "$content" in
    *"/nlohmann/json/releases/download/v3.12.0/json.hpp"*)
        echo "aaf127c04cb31c406e5b04a63f1ae89369fccde6d8fa7cdda1ed4f32dfc5de63  $target" ;;
    *"microsoft.ml.onnxruntime.1.32.0.nupkg"*)
        echo "a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db  $target" ;;
    *"vosk-linux-aarch64-0.3.45.zip"*)
        echo "45e95d37755deb07568e79497d7feba8c03aee5a9e071df29961aa023fd94541  $target" ;;
    *"vosk-linux-x86_64-0.3.45.zip"*)
        echo "bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2  $target" ;;
    *"vosk-0.3.44-py3-none-macosx_10_6_universal2.whl"*)
        echo "029d0b3d6a5cff874c575b8a5814a4cccfb37608cff52e846c02a8c67a882801  $target" ;;
    *"/nlohmann/json/v3.12.0/LICENSE.MIT"*)
        echo "46a65cffd1ea955132d95a8dd921640714a8d6b537d2e4e482d31145ae95b603  $target" ;;
    *"cmake-4.5.1-linux-aarch64.tar.gz"*)
        echo "3bec208f11ed96c173032eeaf97937c54dd246acefee22acd7794a6b4e70d536  $target" ;;
    *"cmake-4.5.1-linux-x86_64.tar.gz"*)
        echo "83b71181fb62b4fe8f26067a9321448572e7a43bd04ff6c7f54a24c33698f16d  $target" ;;
    *)
        echo "0000000000000000000000000000000000000000000000000000000000000000  $target" ;;
esac
""",
    )
    write_executable(
        shim_dir / "shasum",
        f"""#!/usr/bin/env bash
set -euo pipefail
shift 2
exec "{shim_dir}/sha256sum" "$1"
""",
    )
    write_executable(
        shim_dir / "git",
        f"""#!/usr/bin/env bash
set -euo pipefail
echo "git $*" >> "{log_file}"
if [ "$1" = "init" ]; then
    target="${{@: -1}}"
    mkdir -p "$target/.git" "$target/libpiper/include" "$target/libpiper/src/main/utils"
    echo "GPL" > "$target/COPYING"
    exit 0
fi
if [ "$1" = "-C" ]; then
    repo="$2"
    shift 2
    cmd="$1"
    shift
    case "$cmd" in
        remote) exit 0 ;;
        fetch)
            rev="${{SHIM_GIT_FETCH_REV:-${{@: -1}}}}"
            echo "$rev" > "$repo/.git/HEAD_REV"
            exit 0
            ;;
        checkout) exit 0 ;;
        rev-parse)
            if [ -f "$repo/.git/HEAD_REV" ]; then
                cat "$repo/.git/HEAD_REV"
                exit 0
            fi
            exit 1
            ;;
        show)
            echo "// stub source $*"
            exit 0
            ;;
    esac
fi
exit 0
""",
    )
    write_executable(
        shim_dir / "curl",
        f"""#!/usr/bin/env bash
set -euo pipefail
echo "curl $*" >> "{log_file}"
out=""
url=""
while [ $# -gt 0 ]; do
    case "$1" in
        --output|-o) out="$2"; shift 2 ;;
        http*|https*) url="$1"; shift ;;
        *) shift ;;
    esac
done
mkdir -p "$(dirname "$out")"
if [ -n "${{SHIM_CORRUPT_URL_MATCH:-}}" ] && [[ "$url" == *"${{SHIM_CORRUPT_URL_MATCH}}"* ]]; then
    echo "CORRUPT_CONTENT" > "$out"
else
    echo "VALID_CONTENT:$url" > "$out"
fi
""",
    )
    write_executable(
        shim_dir / "patch",
        """#!/usr/bin/env bash
set -euo pipefail
cat >/dev/null
""",
    )
    write_executable(
        shim_dir / "unzip",
        """#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = "-p" ]; then
    archive="$2"
    if ! grep -q "macosx_10_6_universal2.whl" "$archive"; then
        echo "Unexpected wheel archive: $archive" >&2
        exit 1
    fi
    echo "fake-dylib"
    exit 0
fi
archive=""
dest=""
while [ $# -gt 0 ]; do
    case "$1" in
        -d) dest="$2"; shift 2 ;;
        -*) shift ;;
        *) archive="$1"; shift ;;
    esac
done
content="$(cat "$archive")"
if [[ "$content" == *"vosk-linux-x86_64-0.3.45.zip"* ]]; then
    pkg="vosk-linux-x86_64-0.3.45"
elif [[ "$content" == *"vosk-linux-aarch64-0.3.45.zip"* ]]; then
    pkg="vosk-linux-aarch64-0.3.45"
else
    echo "Unexpected vosk archive content: $content" >&2
    exit 1
fi
mkdir -p "$dest/$pkg"
touch "$dest/$pkg/libvosk.so" "$dest/$pkg/vosk_api.h"
""",
    )
    write_executable(
        shim_dir / "install_name_tool",
        f"""#!/usr/bin/env bash
set -euo pipefail
echo "install_name_tool $*" >> "{log_file}"
""",
    )
    write_executable(
        shim_dir / "cmake",
        f"""#!/usr/bin/env bash
set -euo pipefail
echo "cmake $*" >> "{log_file}"
if [ "${{1:-}}" = "--version" ]; then
    echo "cmake version 3.30.0"
    exit 0
fi
if [ "${{1:-}}" = "--build" ]; then
    exit 0
fi
if [ "${{1:-}}" = "--install" ]; then
    build_dir="$2"
    prefix="$(awk -F= '/^CMAKE_INSTALL_PREFIX=/{{print $2}}' "$build_dir/CMakeCache.txt")"
    mkdir -p "$prefix/bin" "$prefix/lib" "$prefix/share/espeak-ng-data"
    printf '#!/usr/bin/env bash\\necho piper-test-1.0\\n' > "$prefix/bin/piper_exe"
    printf '#!/usr/bin/env bash\\necho vosk-worker-test-1.0\\n' > "$prefix/bin/soundbot-vosk-worker"
    chmod +x "$prefix/bin/piper_exe" "$prefix/bin/soundbot-vosk-worker"
    exit 0
fi
src=""
build=""
prefix=""
while [ $# -gt 0 ]; do
    case "$1" in
        -S) src="$2"; shift 2 ;;
        -B) build="$2"; shift 2 ;;
        -DCMAKE_INSTALL_PREFIX=*) prefix="${{1#-DCMAKE_INSTALL_PREFIX=}}"; shift ;;
        *) shift ;;
    esac
done
mkdir -p "$build"
printf 'CMAKE_HOME_DIRECTORY:INTERNAL=%s\\nCMAKE_INSTALL_PREFIX=%s\\n' "$src" "$prefix" > "$build/CMakeCache.txt"
if [[ "$build" == *piper-build ]]; then
    if [ "${{SHIM_UNAME_S}}" = "Darwin" ]; then
        ort_dir="$src/lib/onnxruntime-osx-${{SHIM_UNAME_M}}-1.32.0"
        mkdir -p "$ort_dir/lib"
        touch "$ort_dir/lib/libonnxruntime.1.32.0.dylib"
    else
        ort_dir="$src/lib/onnxruntime-linux-${{SHIM_UNAME_M}}-1.32.0"
        mkdir -p "$ort_dir/lib"
        touch "$ort_dir/lib/libonnxruntime.so.1.32.0"
    fi
    echo "ORT-LICENSE" > "$ort_dir/LICENSE"
    echo "ORT-NOTICES" > "$ort_dir/ThirdPartyNotices.txt"
    mkdir -p "$build/espeak_ng/src/espeak_ng_external"
    mkdir -p "$build/espeak_ng/src/espeak_ng_external-build/_deps/sonic-git-src"
    mkdir -p "$build/open_jtalk/src/openjtalk_external/src/mecab"
    mkdir -p "$build/open_jtalk/src/openjtalk_external/src/mecab-naist-jdic"
    echo "ESPEAK" > "$build/espeak_ng/src/espeak_ng_external/COPYING"
    echo "SONIC" > "$build/espeak_ng/src/espeak_ng_external-build/_deps/sonic-git-src/LICENSE"
    echo "OJ" > "$build/open_jtalk/src/openjtalk_external/src/COPYING"
    echo "MECAB" > "$build/open_jtalk/src/openjtalk_external/src/mecab/COPYING"
    echo "DICT" > "$build/open_jtalk/src/openjtalk_external/src/mecab-naist-jdic/COPYING"
fi
""",
    )


class SetupNativeVoiceTests(unittest.TestCase):
    def run_setup(
        self,
        native_root: Path,
        shim_dir: Path,
        uname_s: str,
        uname_m: str,
        extra_env: dict[str, str] | None = None,
    ) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        env["PATH"] = f"{shim_dir}:{env.get('PATH', '')}"
        env["SHIM_UNAME_S"] = uname_s
        env["SHIM_UNAME_M"] = uname_m
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["bash", str(SCRIPT), str(native_root)],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_initial_provisioning_and_subsequent_idempotent_run_all_platforms(self):
        for os_name, arch in PLATFORMS:
            with self.subTest(os=os_name, arch=arch), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                shim_dir = root / "bin"
                shim_dir.mkdir()
                log_file = root / "calls.log"
                build_shim_bin(shim_dir, log_file)
                native_root = root / "voice-native"

                first = self.run_setup(native_root, shim_dir, os_name, arch)
                self.assertEqual(first.returncode, 0, first.stderr)
                self.assertTrue((native_root / "install/bin/piper_exe").is_file())
                self.assertTrue((native_root / "install/bin/soundbot-vosk-worker").is_file())
                self.assertEqual(
                    (native_root / "piper-source/.git/HEAD_REV").read_text().strip(),
                    PIPER_REV,
                )
                first_log = log_file.read_text()
                self.assertIn(f"fetch --depth 1 origin {PIPER_REV}", first_log)
                self.assertIn("json.hpp", first_log)

                if os_name == "Darwin":
                    self.assertIn("@loader_path/../lib", first_log)
                    self.assertIn("vosk-0.3.44-py3-none-macosx_10_6_universal2.whl", first_log)
                    self.assertIn("install_name_tool -id @rpath/libvosk.dylib", first_log)
                    self.assertIn("libvosk.dylib", first_log)
                    ort_link = (
                        native_root
                        / f"piper-source/libpiper/lib/onnxruntime-osx-{arch}-1.32.0/lib/libonnxruntime.1.dylib"
                    )
                    self.assertTrue(ort_link.is_symlink())
                else:
                    expected_vosk = f"vosk-linux-{arch}-0.3.45.zip"
                    self.assertIn("$ORIGIN/../lib", first_log)
                    self.assertIn(expected_vosk, first_log)
                    self.assertNotIn("macosx_10_6_universal2.whl", first_log)
                    self.assertNotIn("install_name_tool", first_log)
                    self.assertIn(f"vosk-linux-{arch}-0.3.45/libvosk.so", first_log)

                # Second run must reuse verified Piper source and cached downloads without re-fetching.
                log_file.write_text("")
                second = self.run_setup(native_root, shim_dir, os_name, arch)
                self.assertEqual(second.returncode, 0, second.stderr)
                second_log = log_file.read_text()
                self.assertNotIn("git init", second_log)
                self.assertNotIn("fetch --depth 1", second_log)
                self.assertNotIn("json.hpp", second_log)
                self.assertNotIn("onnxruntime.nupkg", second_log)
                self.assertNotIn("vosk.zip", second_log)
                self.assertNotIn("vosk-macos.whl", second_log)

    def test_incompatible_piper_revision_and_corrupt_download_reprovision_all_platforms(self):
        for os_name, arch in PLATFORMS:
            with self.subTest(os=os_name, arch=arch), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                shim_dir = root / "bin"
                shim_dir.mkdir()
                log_file = root / "calls.log"
                build_shim_bin(shim_dir, log_file)
                native_root = root / "voice-native"

                # Seed stale incompatible cache (old Piper SHA, stale build dir, corrupt json.hpp).
                (native_root / "piper-source/.git").mkdir(parents=True)
                (native_root / "piper-source/.git/HEAD_REV").write_text(
                    "0000000000000000000000000000000000000000\n"
                )
                (native_root / "piper-build").mkdir(parents=True)
                stale_marker = native_root / "piper-build/stale.marker"
                stale_marker.write_text("old-build")
                (native_root / "downloads").mkdir(parents=True)
                (native_root / "downloads/json.hpp").write_text("CORRUPT_CONTENT\n")

                result = self.run_setup(native_root, shim_dir, os_name, arch)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("Incompatible cached Piper source", result.stderr)
                self.assertIn("Cached download checksum mismatch; re-downloading", result.stderr)
                self.assertFalse(
                    stale_marker.exists(),
                    "stale piper-build must be wiped on revision mismatch",
                )
                self.assertEqual(
                    (native_root / "piper-source/.git/HEAD_REV").read_text().strip(),
                    PIPER_REV,
                )
                self.assertNotIn(
                    "CORRUPT_CONTENT",
                    (native_root / "downloads/json.hpp").read_text(),
                )

    def test_fails_closed_when_fetched_piper_revision_still_mismatches(self):
        for os_name, arch in PLATFORMS:
            with self.subTest(os=os_name, arch=arch), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                shim_dir = root / "bin"
                shim_dir.mkdir()
                log_file = root / "calls.log"
                build_shim_bin(shim_dir, log_file)
                native_root = root / "voice-native"

                result = self.run_setup(
                    native_root,
                    shim_dir,
                    os_name,
                    arch,
                    extra_env={"SHIM_GIT_FETCH_REV": "1111111111111111111111111111111111111111"},
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Piper source revision mismatch", result.stderr)

    def test_fails_closed_when_fresh_download_checksum_fails(self):
        for os_name, arch in PLATFORMS:
            with self.subTest(os=os_name, arch=arch), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                shim_dir = root / "bin"
                shim_dir.mkdir()
                log_file = root / "calls.log"
                build_shim_bin(shim_dir, log_file)
                native_root = root / "voice-native"

                result = self.run_setup(
                    native_root,
                    shim_dir,
                    os_name,
                    arch,
                    extra_env={"SHIM_CORRUPT_URL_MATCH": "json.hpp"},
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Checksum mismatch", result.stderr)
                self.assertFalse((native_root / "downloads/json.hpp").exists())

    def test_ci_isolates_native_voice_cache_from_rust_target(self):
        ci_rust = (ROOT / ".github/workflows/ci-rust.yml").read_text(encoding="utf-8")
        action = (ROOT / ".github/actions/setup-native-voice/action.yml").read_text(
            encoding="utf-8"
        )
        shared_key_match = re.search(r"shared-key:\s*backend-arm64-v(\d+)\b", ci_rust)
        self.assertIsNotNone(
            shared_key_match,
            "ci-rust.yml must define a versioned shared-key (backend-arm64-v<N>) for rust-cache",
        )
        assert shared_key_match is not None
        self.assertGreaterEqual(
            int(shared_key_match.group(1)),
            2,
            "rust-cache shared-key must stay >= v2 to avoid restoring legacy unisolated voice-native caches",
        )
        self.assertIn("rm -rf apps/server-rust/target/voice-native", ci_rust)
        self.assertIn("path: .cache/voice-native", action)
        self.assertIn(
            "hashFiles('scripts/setup-native-voice.sh', 'apps/server-rust/native/voice/**')",
            action,
        )
        self.assertIn('bash ../../scripts/setup-native-voice.sh "$native_root"', action)


if __name__ == "__main__":
    unittest.main()
