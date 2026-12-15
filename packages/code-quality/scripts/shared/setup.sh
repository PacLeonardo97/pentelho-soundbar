#!/usr/bin/env bash

set -e

bash ../../scripts/toolchain.sh exec python \
    python3 -m venv .cache/python

.cache/python/bin/python -m pip install \
    -r requirements.txt
