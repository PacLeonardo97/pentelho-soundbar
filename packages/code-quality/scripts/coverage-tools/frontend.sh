#!/usr/bin/env bash

set -e
set -o pipefail
mkdir -p .cache/reports
rm -f .cache/reports/frontend.lcov

cd ../..

node     --import tsx     --test     --experimental-test-coverage     --test-coverage-include='apps/web/src/**'     --test-coverage-include='packages/shared/src/**'     --test-reporter=spec     --test-reporter-destination=stdout     --test-reporter=lcov     --test-reporter-destination=packages/code-quality/.cache/reports/frontend.lcov     apps/web/tests/*.test.mjs

test -s packages/code-quality/.cache/reports/frontend.lcov
