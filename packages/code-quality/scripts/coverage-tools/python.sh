#!/usr/bin/env bash

set -e
set -o pipefail
export PYTHONDONTWRITEBYTECODE=1

mkdir -p .cache/reports

rm -f .cache/reports/python.xml

PYTHON="$PWD/.cache/python/bin/python"
REPORT="$PWD/.cache/reports/python.xml"

export COVERAGE_FILE="$PWD/.cache/reports/.coverage"

cd ../..

"$PYTHON" -m coverage erase

TEST_STATUS=0

"$PYTHON" -m coverage run \
    --source=scripts,packages/code-quality/scripts \
    --omit='*/tests/*' \
    packages/code-quality/scripts/shared/run-python-tests.py &

TEST_PID=$!

stop_tests() {
    local status="$1"

    trap '' INT TERM

    kill -TERM "$TEST_PID" 2>/dev/null || true
    wait "$TEST_PID" 2>/dev/null || true

    exit "$status"
}

trap 'stop_tests 130' INT
trap 'stop_tests 143' TERM

wait "$TEST_PID" || TEST_STATUS=$?

trap - INT TERM

"$PYTHON" -m coverage xml -o "$REPORT"

test -s "$REPORT"

if [ "$TEST_STATUS" -ne 0 ]; then
    echo "[Coverage] Python tests failed: $TEST_STATUS"
    echo "[Coverage] Partial report generated."
    exit "$TEST_STATUS"
fi
