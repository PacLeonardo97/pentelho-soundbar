#!/usr/bin/env bash
# Explicit setup only: install native voice binaries into a project-local prefix.
set -euo pipefail
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
native_root="${1:-$repo_root/apps/server-rust/target/voice-native}"
native_prefix="$native_root/install"
mkdir -p "$native_root/downloads" "$native_prefix/bin" "$native_prefix/lib"

sha256_file() {
    local target="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$target" | cut -d ' ' -f 1
    else
        shasum -a 256 "$target" | cut -d ' ' -f 1
    fi
}

download() {
    local url="$1" target="$2" expected="$3"
    local actual=""
    if [ -f "$target" ]; then
        actual="$(sha256_file "$target")"
        if [ "$actual" != "$expected" ]; then
            echo "Cached download checksum mismatch; re-downloading: $target" >&2
            rm -f "$target"
            actual=""
        fi
    fi
    if [ ! -f "$target" ]; then
        curl --proto '=https' --proto-redir '=https' --fail --location --silent --show-error "$url" --output "$target.part"
        mv "$target.part" "$target"
        actual="$(sha256_file "$target")"
    fi
    if [ "$actual" != "$expected" ]; then
        rm -f "$target"
        echo "Checksum mismatch: $target" >&2
        exit 1
    fi
}

invalidate_stale_cmake_build() {
    local build_dir="$1" expected_source="$2"
    if [ ! -f "$build_dir/CMakeCache.txt" ]; then
        return 0
    fi
    local cached_source
    cached_source="$(awk -F= '/^CMAKE_HOME_DIRECTORY:INTERNAL=/{print $2; exit}' "$build_dir/CMakeCache.txt" || true)"
    if [ -n "$cached_source" ] && [ "$cached_source" != "$expected_source" ]; then
        echo "Stale CMake build directory detected ($cached_source != $expected_source); resetting: $build_dir" >&2
        rm -rf "$build_dir"
    fi
}

native_os="$(uname -s)"
native_arch="$(uname -m)"
cmake_bin="$(command -v cmake || true)"
if [ -z "$cmake_bin" ] || ! "$cmake_bin" --version | head -n 1 | awk '{split($3,v,"."); exit !(v[1]>3 || (v[1]==3 && v[2]>=26))}'; then
    if [ "$native_os" != Linux ]; then
        echo 'Install CMake >= 3.26 explicitly, then rerun setup-native-voice.sh' >&2
        exit 1
    fi
    case "$native_arch" in
        aarch64) cmake_hash=3bec208f11ed96c173032eeaf97937c54dd246acefee22acd7794a6b4e70d536 ;;
        x86_64) cmake_hash=83b71181fb62b4fe8f26067a9321448572e7a43bd04ff6c7f54a24c33698f16d ;;
        *) echo 'Unsupported native architecture' >&2; exit 1 ;;
    esac
    download "https://github.com/Kitware/CMake/releases/download/v4.5.1/cmake-4.5.1-linux-$native_arch.tar.gz" "$native_root/downloads/cmake.tar.gz" "$cmake_hash"
    tar -xzf "$native_root/downloads/cmake.tar.gz" -C "$native_root"
    cmake_bin="$native_root/cmake-4.5.1-linux-$native_arch/bin/cmake"
fi

piper_revision=f75591b90419460f8ae6414389ebe313b6cfbe73
piper_source="$native_root/piper-source"
if [ -e "$piper_source" ]; then
    current_piper_revision=""
    if [ -d "$piper_source/.git" ]; then
        current_piper_revision="$(git -C "$piper_source" rev-parse HEAD 2>/dev/null || true)"
    fi
    if [ "$current_piper_revision" != "$piper_revision" ]; then
        echo "Incompatible cached Piper source (${current_piper_revision:-missing}); reprovisioning $piper_revision" >&2
        rm -rf "$piper_source" "$native_root/piper-build"
    fi
fi
if [ ! -d "$piper_source/.git" ]; then
    git init -q "$piper_source"
    git -C "$piper_source" remote add origin https://github.com/OHF-Voice/piper1-gpl.git
    git -C "$piper_source" fetch --depth 1 origin "$piper_revision"
    git -C "$piper_source" checkout --detach FETCH_HEAD
fi
if [ "$(git -C "$piper_source" rev-parse HEAD)" != "$piper_revision" ]; then
    echo 'Piper source revision mismatch' >&2; exit 1
fi

download https://github.com/nlohmann/json/releases/download/v3.12.0/json.hpp "$native_root/downloads/json.hpp" aaf127c04cb31c406e5b04a63f1ae89369fccde6d8fa7cdda1ed4f32dfc5de63
cp "$native_root/downloads/json.hpp" "$piper_source/libpiper/include/json.hpp"
download https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.32.0/microsoft.ml.onnxruntime.1.32.0.nupkg "$native_root/downloads/onnxruntime.nupkg" a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db
mkdir -p "$piper_source/libpiper/download"
cp "$native_root/downloads/onnxruntime.nupkg" "$piper_source/libpiper/download/microsoft.ml.onnxruntime.1.32.0.nupkg"
# Disable native runtime telemetry: local voice inference must remain offline.
cp "$repo_root/apps/server-rust/native/voice/dependency-hardening.cmake" "$piper_source/libpiper/"
for source_file in libpiper/CMakeLists.txt libpiper/src/piper.cpp libpiper/src/main/utils/wavfile.cpp libpiper/src/main/utils/wav_headers.cpp; do
    git -C "$piper_source" show "$piper_revision:$source_file" > "$piper_source/$source_file"
done
patch -d "$piper_source" -p1 < "$repo_root/apps/server-rust/native/voice/piper-offline.patch"
if [ "$native_os" = Darwin ]; then native_rpath='@loader_path/../lib'; else native_rpath=\$ORIGIN/../lib; fi
invalidate_stale_cmake_build "$native_root/piper-build" "$piper_source/libpiper"
onnx_flags=()
if [ ! -f "$native_root/piper-build/CMakeCache.txt" ]; then
    onnx_flags=(-DONNXRUNTIME_SHA256=a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db)
fi
"$cmake_bin" -S "$piper_source/libpiper" -B "$native_root/piper-build" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$native_prefix" \
    -DCMAKE_INSTALL_RPATH="$native_rpath" -DONNXRUNTIME_VERSION=1.32.0 ${onnx_flags[@]+"${onnx_flags[@]}"}
# ONNX Runtime >= 1.32 uses the major-version macOS install name.
if [ "$native_os" = Darwin ]; then
    for ort_lib in "$piper_source"/libpiper/lib/onnxruntime-osx-*/lib; do
        ln -sf libonnxruntime.1.32.0.dylib "$ort_lib/libonnxruntime.1.dylib"
    done
fi
"$cmake_bin" --build "$native_root/piper-build" --parallel "${VOICE_BUILD_JOBS:-2}"
"$cmake_bin" --install "$native_root/piper-build"
ln -sfn ../share/espeak-ng-data "$native_prefix/bin/espeak-ng-data"

case "$native_os:$native_arch" in
    Linux:aarch64) vosk_platform=linux-aarch64; vosk_hash=45e95d37755deb07568e79497d7feba8c03aee5a9e071df29961aa023fd94541 ;;
    Linux:x86_64) vosk_platform=linux-x86_64; vosk_hash=bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2 ;;
    Darwin:arm64|Darwin:x86_64) vosk_platform=macos ;;
    *) echo 'Unsupported native voice platform' >&2; exit 1 ;;
esac
# The ARM64 package also supplies the stable public C header on macOS.
header_platform="$vosk_platform"
if [ "$vosk_platform" = macos ]; then header_platform=linux-aarch64; vosk_hash=45e95d37755deb07568e79497d7feba8c03aee5a9e071df29961aa023fd94541; fi
download "https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-$header_platform-0.3.45.zip" "$native_root/downloads/vosk.zip" "$vosk_hash"
vosk_include="$native_root/vosk-source/vosk-$header_platform-0.3.45"
if [ ! -d "$vosk_include" ]; then
    rm -rf "$native_root/vosk-source" "$native_root/vosk-build"
fi
unzip -oq "$native_root/downloads/vosk.zip" -d "$native_root/vosk-source"
if [ "$vosk_platform" = macos ]; then
    # Extract only the official native dylib; no Python modules or interpreter are installed.
    download https://files.pythonhosted.org/packages/44/19/5e8299237bc2005c3d155d3b48adba6fd6484465ad5c970302fc1d37947d/vosk-0.3.44-py3-none-macosx_10_6_universal2.whl "$native_root/downloads/vosk-macos.whl" 029d0b3d6a5cff874c575b8a5814a4cccfb37608cff52e846c02a8c67a882801
    unzip -p "$native_root/downloads/vosk-macos.whl" vosk/libvosk.dyld > "$native_prefix/lib/libvosk.dylib"
    install_name_tool -id @rpath/libvosk.dylib "$native_prefix/lib/libvosk.dylib"
    vosk_library="$native_prefix/lib/libvosk.dylib"
else
    vosk_library="$vosk_include/libvosk.so"
fi
invalidate_stale_cmake_build "$native_root/vosk-build" "$repo_root/apps/server-rust/native/voice"
"$cmake_bin" -S "$repo_root/apps/server-rust/native/voice" -B "$native_root/vosk-build" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$native_prefix" \
    -DVOSK_INCLUDE_DIR="$vosk_include" -DVOSK_LIBRARY="$vosk_library" \
    -DJSON_INCLUDE_DIR="$native_root/downloads"
"$cmake_bin" --build "$native_root/vosk-build" --parallel "${VOICE_BUILD_JOBS:-2}"
"$cmake_bin" --install "$native_root/vosk-build"
# Preserve third-party licenses with the installed application dependencies.
mkdir -p "$native_prefix/share/licenses/piper" "$native_prefix/share/licenses/json" "$native_prefix/share/licenses/vosk"
cp "$piper_source/COPYING" "$native_prefix/share/licenses/piper/"
curl --proto '=https' --fail --location --silent --show-error https://raw.githubusercontent.com/alphacep/vosk-api/v0.3.45/COPYING --output "$native_prefix/share/licenses/vosk/COPYING"
printf '%s\n' 'nlohmann/json: MIT license; copyright and license retained in LICENSE.MIT' > "$native_prefix/share/licenses/json/NOTICE"
download https://raw.githubusercontent.com/nlohmann/json/v3.12.0/LICENSE.MIT "$native_root/downloads/json-LICENSE.MIT" 46a65cffd1ea955132d95a8dd921640714a8d6b537d2e4e482d31145ae95b603
cp "$native_root/downloads/json-LICENSE.MIT" "$native_prefix/share/licenses/json/LICENSE.MIT"
rm -f "$native_prefix/share/licenses/json/json.hpp"
# Preserve bundled runtime notices, not SDK headers/source trees.
mkdir -p "$native_prefix/share/licenses/onnxruntime" "$native_prefix/share/licenses/espeak-ng" "$native_prefix/share/licenses/open-jtalk"
for notice in "$piper_source"/libpiper/lib/onnxruntime-*/LICENSE "$piper_source"/libpiper/lib/onnxruntime-*/ThirdPartyNotices.txt; do
    cp "$notice" "$native_prefix/share/licenses/onnxruntime/"
done
cp "$native_root"/piper-build/espeak_ng/src/espeak_ng_external/COPYING* "$native_prefix/share/licenses/espeak-ng/"
mkdir -p "$native_prefix/share/licenses/sonic"
cp "$native_root/piper-build/espeak_ng/src/espeak_ng_external-build/_deps/sonic-git-src/LICENSE" "$native_prefix/share/licenses/sonic/"
cp "$native_root/piper-build/open_jtalk/src/openjtalk_external/src/COPYING" "$native_prefix/share/licenses/open-jtalk/"
cp "$native_root/piper-build/open_jtalk/src/openjtalk_external/src/mecab/COPYING" "$native_prefix/share/licenses/open-jtalk/MECAB-COPYING"
cp "$native_root/piper-build/open_jtalk/src/openjtalk_external/src/mecab-naist-jdic/COPYING" "$native_prefix/share/licenses/open-jtalk/DICTIONARY-COPYING"
"$native_prefix/bin/piper_exe" --version
"$native_prefix/bin/soundbot-vosk-worker" --version
