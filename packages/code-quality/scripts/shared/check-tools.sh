#!/usr/bin/env bash

set -e
set -o pipefail

bash ../../scripts/toolchain.sh check quality

test -x .cache/python/bin/python

.cache/python/bin/python -c \
    "import coverage; assert coverage.__version__ == '7.18.0'"
