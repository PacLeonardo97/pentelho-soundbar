#!/bin/bash
set -eu
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$ROOT/apps/server-rust"
# Preserve existing local configuration; a backend-local file takes precedence.
set -a
if [ -f "$ROOT/.env" ]; then
    # shellcheck source=/dev/null
    source "$ROOT/.env"
fi
if [ -f .env ]; then
    # shellcheck source=/dev/null
    source .env
fi
set +a
exec bash "$ROOT/scripts/toolchain.sh" exec watch cargo watch -w src -w Cargo.toml -w Cargo.lock -x run
