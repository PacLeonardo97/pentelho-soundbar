#!/usr/bin/env bash
# Consolidated test orchestrator for Pentelho Soundbar.
# Usage: bash scripts/run-tests.sh [all|rust|frontend|python|containers]
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
suite="${1:-all}"
tools="$repo_root/scripts/toolchain.sh"

run_rust() {
    local rust_dir="$repo_root/apps/server-rust"
    local native_bin="$rust_dir/target/voice-native/install/bin"
    local cadu_model="$rust_dir/data/models/piper/pt_BR-cadu-medium.onnx"
    local vosk_model="$rust_dir/data/models/vosk-model-small-pt-0.3"
    local whisper_model="$rust_dir/data/models/whisper/ggml-tiny.bin"

    echo "==> [rust] cargo test --locked --workspace --all-features --no-fail-fast"
    (
        cd "$rust_dir"
        bash "$tools" exec rust cargo test --locked --workspace --all-features --no-fail-fast
    )

    if [[ -x "$native_bin/piper_exe" && -x "$native_bin/soundbot-vosk-worker" && -f "$cadu_model" && -d "$vosk_model" ]]; then
        echo "==> [rust] native voice runtime integration suite"
        (
            cd "$rust_dir"
            bash "$tools" exec rust cargo test --locked --test voice_native_runtime -- --ignored --test-threads=1
        )
    elif [[ "${REQUIRE_NATIVE_VOICE_TESTS:-0}" = "1" ]]; then
        echo "ERROR: REQUIRE_NATIVE_VOICE_TESTS=1 but native voice binaries or models are missing" >&2
        return 1
    else
        echo "==> [rust] skipping native voice runtime suite (native binaries/models not installed; set REQUIRE_NATIVE_VOICE_TESTS=1 to require)"
    fi

    if [[ -f "$whisper_model" ]]; then
        echo "==> [rust] real Whisper model integration test"
        (
            cd "$rust_dir"
            bash "$tools" exec rust cargo test --locked --test voice_triggers real_whisper_models_load_infer_and_switch_cleanly_when_present -- --ignored --nocapture
        )
    elif [[ "${REQUIRE_NATIVE_VOICE_TESTS:-0}" = "1" ]]; then
        echo "ERROR: REQUIRE_NATIVE_VOICE_TESTS=1 but Whisper model $whisper_model is missing" >&2
        return 1
    fi

    echo "==> [rust] media infrastructure boundary checks"
    bash "$tools" exec python python3 -B "$repo_root/scripts/check-media-boundaries.py" --metadata
}

run_frontend() {
    if [[ "${SKIP_FRONTEND_UNIT:-0}" != "1" ]]; then
        echo "==> [frontend] unit tests"
        bash "$tools" exec node npm run test --workspace=@soundbot/web -- --run
    fi
    echo "==> [frontend] browser regression tests"
    bash "$tools" exec node npm run test:browser --workspace=@soundbot/web
}

run_python() {
    echo "==> [python] toolchain consistency check"
    bash "$tools" exec python python3 -B "$repo_root/scripts/check-toolchains.py"
    echo "==> [python] repository script unit & integration tests"
    bash "$tools" exec all python3 -B -m unittest discover -s "$repo_root/scripts/tests" -p 'test_*.py' -v
    echo "==> [python] code-quality suite tests"
    bash "$tools" exec all python3 -B -m unittest discover -s "$repo_root/packages/code-quality/scripts/tests" -p 'test_*.py' -v
}

run_containers() {
    echo "==> [containers] Docker build-context exclusions"
    bash "$tools" exec python python3 -B "$repo_root/scripts/test-docker-contexts.py"
    if command -v shellcheck >/dev/null 2>&1; then
        echo "==> [containers] shellcheck"
        shellcheck \
            "$repo_root/scripts/prepare-native-voice-runtime.sh" \
            "$repo_root/scripts/setup-native-voice.sh" \
            "$repo_root/scripts/run-tests.sh"
    elif [[ "${CI:-false}" = "true" ]]; then
        echo "ERROR: shellcheck is required in CI" >&2
        return 1
    fi
}

case "$suite" in
    rust) run_rust ;;
    frontend) run_frontend ;;
    python) run_python ;;
    containers) run_containers ;;
    all)
        run_rust
        run_frontend
        run_python
        run_containers
        ;;
    *)
        echo "Usage: bash scripts/run-tests.sh [all|rust|frontend|python|containers]" >&2
        exit 2
        ;;
esac
