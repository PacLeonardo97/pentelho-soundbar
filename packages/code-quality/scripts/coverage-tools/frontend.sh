#!/usr/bin/env bash

set -e
set -o pipefail
mkdir -p .cache/reports
rm -f .cache/reports/frontend.lcov
rm -rf .cache/reports/vitest

cd ../..

bash scripts/toolchain.sh exec node npm run test:coverage --workspace=@soundbot/web
python3 -B -c '
from pathlib import Path
root = Path.cwd().resolve()
web = root / "apps/web"
src = root / "packages/code-quality/.cache/reports/vitest/lcov.info"
dst = root / "packages/code-quality/.cache/reports/frontend.lcov"
lines = []
for raw in src.read_text(encoding="utf-8").splitlines():
    if raw.startswith("SF:"):
        p = Path(raw[3:])
        resolved = p.resolve() if p.is_absolute() else (web / p).resolve()
        try:
            rel = resolved.relative_to(root).as_posix()
        except ValueError:
            rel = p.as_posix()
        lines.append(f"SF:{rel}")
    else:
        lines.append(raw)
dst.write_text("\n".join(lines) + "\n", encoding="utf-8")
'
rm -rf packages/code-quality/.cache/reports/vitest

test -s packages/code-quality/.cache/reports/frontend.lcov
