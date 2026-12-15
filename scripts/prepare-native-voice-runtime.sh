#!/usr/bin/env bash
# Export only ELF providers, voice data and required notices from the build SDK.
set -euo pipefail
prefix="${1:?native install prefix required}"
runtime="${2:?runtime output directory required}"
mkdir -p "$runtime/bin" "$runtime/lib" "$runtime/share/licenses"
for binary in piper_exe soundbot-vosk-worker; do
    install -m755 "$prefix/bin/$binary" "$runtime/bin/$binary"
    strip --strip-unneeded "$runtime/bin/$binary"
done
cp -a "$prefix"/lib/*.so* "$runtime/lib/"
find "$runtime/lib" -type f -name '*.so*' -exec strip --strip-unneeded '{}' +
cp -a "$prefix/share/espeak-ng-data" "$runtime/share/"
cp -a "$prefix/share/licenses/." "$runtime/share/licenses/"
ln -s ../share/espeak-ng-data "$runtime/bin/espeak-ng-data"
test -s "$runtime/share/licenses/json/LICENSE.MIT"
test -s "$runtime/share/licenses/onnxruntime/ThirdPartyNotices.txt"
# Headers, archives, build tools and model weights never belong to this output.
test ! -e "$runtime/include"
unexpected="$(find "$runtime" -type f \( -name '*.h' -o -name '*.hpp' -o -name '*.a' \) -print -quit)"
if [ -n "$unexpected" ]; then
    echo 'Unexpected build artifact in native voice runtime' >&2
    exit 1
fi
