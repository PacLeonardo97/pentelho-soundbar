#!/usr/bin/env bash
# Consolidated test orchestrator for Pentelho Soundbar.
# Usage: bash scripts/run-tests.sh [all|rust|rust-unit|frontend|frontend-unit|frontend-components|frontend-e2e|python|containers]
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
suite="${1:-all}"
tools="$repo_root/scripts/toolchain.sh"

run_rust_unit() {
    local rust_dir="$repo_root/apps/server-rust"

    if [[ "${RUST_TESTS_VIA_COVERAGE:-0}" == "1" ]]; then
        echo "==> [rust] consolidated instrumented test + coverage pass (cargo llvm-cov)"
        (
            cd "$repo_root/packages/code-quality"
            bash "$tools" exec rust bash scripts/coverage-tools/rust.sh
        )
    else
        echo "==> [rust] cargo test --locked --workspace --all-features --no-fail-fast"
        (
            cd "$rust_dir"
            bash "$tools" exec rust cargo test --locked --workspace --all-features --no-fail-fast
        )
    fi

    echo "==> [rust] media infrastructure boundary checks"
    bash "$tools" exec python python3 -B "$repo_root/scripts/check-media-boundaries.py" --metadata
}

run_rust() {
    local rust_dir="$repo_root/apps/server-rust"
    local native_bin="$rust_dir/target/voice-native/install/bin"
    local cadu_model="$rust_dir/data/models/piper/pt_BR-cadu-medium.onnx"
    local vosk_model="$rust_dir/data/models/vosk-model-small-pt-0.3"
    local whisper_model="$rust_dir/data/models/whisper/ggml-tiny.bin"

    run_rust_unit

    if [[ ! -x "$native_bin/piper_exe" || ! -x "$native_bin/soundbot-vosk-worker" || ! -f "$cadu_model" || ! -d "$vosk_model" ]]; then
        echo "ERROR: Mandatory native voice runtime binaries or models are missing." >&2
        echo "Expected: $native_bin/piper_exe, $native_bin/soundbot-vosk-worker, $cadu_model, $vosk_model" >&2
        echo "Run bash scripts/setup-native-voice.sh and install required models, or run 'rust-unit' explicitly." >&2
        return 1
    fi

    echo "==> [rust] native voice runtime integration suite"
    (
        cd "$rust_dir"
        bash "$tools" exec rust cargo test --locked --test voice_native_runtime -- --ignored --test-threads=1
    )

    if [[ ! -f "$whisper_model" ]]; then
        echo "ERROR: Mandatory Whisper test model is missing: $whisper_model" >&2
        return 1
    fi

    echo "==> [rust] real Whisper model integration test"
    (
        cd "$rust_dir"
        bash "$tools" exec rust cargo test --locked --test voice_triggers real_whisper_models_load_infer_and_switch_cleanly_when_present -- --ignored --nocapture
    )
}

run_frontend_unit() {
    echo "==> [frontend] Vitest unit tests"
    bash "$tools" exec node npm run test:unit --workspace=@soundbot/web
}

run_frontend_components() {
    echo "==> [frontend] Vitest component tests"
    bash "$tools" exec node npm run test:components --workspace=@soundbot/web
}

run_frontend_e2e() {
    local web_dir="$repo_root/apps/web"
    rm -rf "$web_dir/blob-report" "$web_dir/blob-report-mocked" "$web_dir/blob-report-real" "$web_dir/blob-report-merged"
    rm -rf "$web_dir/test-results/mocked" "$web_dir/test-results/real"

    echo "==> [frontend] Playwright E2E mocked suite (parallel workers)"
    local mocked_rc=0
    local real_rc=0
    E2E_BLOB_REPORT=1 E2E_BLOB_DIR=blob-report-mocked E2E_RESULTS_DIR=test-results/mocked \
        bash "$tools" exec node npm run test:e2e:mocked --workspace=@soundbot/web || mocked_rc=$?

    echo "==> [frontend] Playwright E2E real-backend suite (isolated SQLite)"
    E2E_BLOB_REPORT=1 E2E_BLOB_DIR=blob-report-real E2E_RESULTS_DIR=test-results/real \
        bash "$tools" exec node npm run test:e2e:real --workspace=@soundbot/web || real_rc=$?

    mkdir -p "$web_dir/blob-report-merged" "$web_dir/test-results"
    local mocked_blobs=0
    local real_blobs=0
    local blob_count=0
    for f in "$web_dir"/blob-report-mocked/*.zip; do
        if [[ -f "$f" ]]; then
            cp "$f" "$web_dir/blob-report-merged/mocked-${blob_count}.zip"
            mocked_blobs=$((mocked_blobs + 1))
            blob_count=$((blob_count + 1))
        fi
    done
    for f in "$web_dir"/blob-report-real/*.zip; do
        if [[ -f "$f" ]]; then
            cp "$f" "$web_dir/blob-report-merged/real-${blob_count}.zip"
            real_blobs=$((real_blobs + 1))
            blob_count=$((blob_count + 1))
        fi
    done

    local verify_rc=0
    if [[ "$mocked_blobs" -eq 0 || "$real_blobs" -eq 0 ]]; then
        echo "ERROR: Missing Playwright blob reports (mocked_blobs=${mocked_blobs}, real_blobs=${real_blobs})" >&2
        verify_rc=1
    fi

    if [[ "$blob_count" -gt 0 ]]; then
        echo "==> [frontend] Merging ${blob_count} Playwright blob reports (mocked=${mocked_blobs}, real=${real_blobs})"
        (
            cd "$web_dir"
            PLAYWRIGHT_HTML_OPEN=never bash "$tools" exec node npx playwright merge-reports --reporter html blob-report-merged
            PLAYWRIGHT_JSON_OUTPUT_NAME=test-results/results.json bash "$tools" exec node npx playwright merge-reports --reporter json blob-report-merged
        ) || verify_rc=1
        python3 -B -c '
import json, pathlib, sys
report_path = pathlib.Path(sys.argv[1])
e2e_root = pathlib.Path(sys.argv[2])
data = json.loads(report_path.read_text(encoding="utf-8"))
projects = {}
reported_files = set()
def walk(suite):
    if suite.get("file"):
        reported_files.add(suite["file"])
    for spec in suite.get("specs", []):
        if spec.get("file"):
            reported_files.add(spec["file"])
        for test in spec.get("tests", []):
            p = test.get("projectName", "unknown")
            projects[p] = projects.get(p, 0) + 1
    for child in suite.get("suites", []):
        walk(child)
for s in data.get("suites", []):
    walk(s)
expected_mocked = sorted(p.name for p in e2e_root.glob("*.spec.ts"))
expected_real = sorted(f"real/{p.name}" for p in (e2e_root / "real").glob("*.spec.ts"))
missing = [f for f in expected_mocked + expected_real if f not in reported_files]
print(f"Merged Playwright report verified: projects={projects} specFiles={len(reported_files)}")
assert projects.get("mocked", 0) > 0, f"missing mocked tests in merged report: {projects}"
assert projects.get("real", 0) > 0, f"missing real tests in merged report: {projects}"
assert not missing, f"spec files missing from merged Playwright report: {missing}"
' "$web_dir/test-results/results.json" "$web_dir/tests/e2e" || verify_rc=1
    fi

    rm -rf "$web_dir/blob-report-mocked" "$web_dir/blob-report-real" "$web_dir/blob-report-merged"

    if [[ "$mocked_rc" -ne 0 || "$real_rc" -ne 0 || "$verify_rc" -ne 0 ]]; then
        return 1
    fi
}

run_frontend() {
    if [[ "${SKIP_FRONTEND_UNIT:-0}" != "1" ]]; then
        echo "==> [frontend] Vitest unit & component tests"
        bash "$tools" exec node npm run test --workspace=@soundbot/web
    fi
    run_frontend_e2e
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
    echo "==> [containers] policy and retention tests"
    bash "$tools" exec python python3 -B -m unittest discover -s "$repo_root/scripts/tests" -p 'test_ghcr_retention.py' -v
    bash "$tools" exec python python3 -B -m unittest discover -s "$repo_root/scripts/tests" -p 'test_image_*.py' -v
    bash "$tools" exec python python3 -B -m unittest discover -s "$repo_root/scripts/tests" -p 'test_container_*.py' -v
    bash "$tools" exec python python3 -B -m unittest discover -s "$repo_root/scripts/tests" -p 'test_authorize_production.py' -v
    echo "==> [containers] Docker build-context exclusions"
    bash "$tools" exec python python3 -B "$repo_root/scripts/test-docker-contexts.py"
    if ! command -v shellcheck >/dev/null 2>&1; then
        echo "ERROR: shellcheck is required for container script verification" >&2
        return 1
    fi
    echo "==> [containers] shellcheck"
    shellcheck \
        "$repo_root/scripts/prepare-native-voice-runtime.sh" \
        "$repo_root/scripts/setup-native-voice.sh" \
        "$repo_root/scripts/run-tests.sh"
}

case "$suite" in
    rust) run_rust ;;
    rust-unit) run_rust_unit ;;
    frontend) run_frontend ;;
    frontend-unit) run_frontend_unit ;;
    frontend-components) run_frontend_components ;;
    frontend-e2e) run_frontend_e2e ;;
    python) run_python ;;
    containers) run_containers ;;
    all)
        run_rust
        run_frontend
        run_python
        run_containers
        ;;
    *)
        echo "Usage: bash scripts/run-tests.sh [all|rust|rust-unit|frontend|frontend-unit|frontend-components|frontend-e2e|python|containers]" >&2
        exit 2
        ;;
esac
