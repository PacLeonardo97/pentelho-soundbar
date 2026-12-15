#!/usr/bin/env bash

set -e
set -o pipefail

cd ../..

python3 packages/code-quality/scripts/coverage-tools/normalize.py