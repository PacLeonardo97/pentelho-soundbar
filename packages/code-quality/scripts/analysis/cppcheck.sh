#!/usr/bin/env bash

set -e
set -o pipefail
mkdir -p .cache/reports
rm -f .cache/reports/cppcheck.xml

cd ../..

cppcheck     --enable=warning,style,performance,portability     --inline-suppr     --relative-paths=.     --xml     --xml-version=2     apps/server-rust/native     2> packages/code-quality/.cache/reports/cppcheck.xml

test -s packages/code-quality/.cache/reports/cppcheck.xml
