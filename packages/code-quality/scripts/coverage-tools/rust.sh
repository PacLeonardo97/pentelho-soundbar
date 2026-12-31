#!/usr/bin/env bash

set -e
set -o pipefail

mkdir -p .cache/reports
rm -f .cache/reports/rust.lcov

REPORT="$PWD/.cache/reports/rust.lcov"
REPO_ROOT="$(cd ../.. && pwd)"

# Keep the instrumented LLVM coverage target outside apps/server-rust/target so it never
# overlaps with Swatinem/rust-cache and is cached cleanly by its dedicated actions/cache step.
export CARGO_LLVM_COV_TARGET_DIR="${CARGO_LLVM_COV_TARGET_DIR:-$PWD/.cache/rust-target}"

cd "$REPO_ROOT/apps/server-rust"

TEST_TARGETS=()

while IFS= read -r target; do
    TEST_TARGETS+=(--test "$target")
done < <(
    cargo metadata \
        --locked \
        --no-deps \
        --format-version 1 |
    python3 -c '
import json
import sys

data = json.load(sys.stdin)

for package in data["packages"]:
    for target in package["targets"]:
        if "test" not in target["kind"]:
            continue

        if target["name"] == "live_ts_connect":
            continue

        print(target["name"])
'
)

if [ "${#TEST_TARGETS[@]}" -eq 0 ]; then
    echo "[Coverage] No integration tests discovered."
    exit 1
fi

echo "[Coverage] Running consolidated Rust unit and integration tests with LLVM coverage."
echo "[Coverage] live_ts_connect excluded pending validation."

cargo llvm-cov \
    --locked \
    --workspace \
    --all-features \
    --no-fail-fast \
    --lib \
    --bins \
    "${TEST_TARGETS[@]}" \
    --lcov \
    --output-path "$REPORT"

test -s "$REPORT"

echo "[Coverage] Running Rust doctests (--doc)."
cargo test --locked --workspace --all-features --doc --no-fail-fast

echo "[Coverage] Rust coverage report generated."
