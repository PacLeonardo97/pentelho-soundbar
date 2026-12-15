"""Development-only quality preview."""

import argparse
import json
import os
import subprocess
import time
import threading
from concurrent.futures import ThreadPoolExecutor
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from report import build_report

ROOT = Path(__file__).resolve().parents[3]
DASHBOARD = Path(__file__).resolve().parent
REPORTS = ROOT / "packages/code-quality/.cache/reports"

TOOLS = ["bash", "scripts/toolchain.sh"]
NPM = TOOLS + ["exec", "node", "npm"]

QUALITY = ["--workspace=@soundbot/code-quality"]

CHECKS = [
    ("Rust tests", ["bash", "scripts/run-tests.sh", "rust"]),
    ("Frontend unit tests", ["bash", "scripts/run-tests.sh", "frontend-unit"]),
    ("React component tests", ["bash", "scripts/run-tests.sh", "frontend-components"]),
    ("Playwright", ["bash", "scripts/run-tests.sh", "frontend-e2e"]),
    ("Python tests", ["bash", "scripts/run-tests.sh", "python"]),
    ("Container tests", ["bash", "scripts/run-tests.sh", "containers"]),
    ("Toolchains", NPM + ["run", "test:toolchains"]),
    ("ESLint", NPM + ["run", "lint", "--workspace=@soundbot/web", "--", "--max-warnings=0"]),
    ("Prettier", NPM + ["run", "format:check", "--workspace=@soundbot/web"]),
    ("TypeScript", NPM + ["run", "typecheck"]),
    ("Rust formatting", TOOLS + [
        "exec", "rust", "cargo", "fmt", "--all",
        "--manifest-path", "apps/server-rust/Cargo.toml", "--", "--check"
    ]),
    ("Clippy", TOOLS + [
        "exec", "rust", "cargo", "clippy", "--locked",
        "--manifest-path", "apps/server-rust/Cargo.toml",
        "--workspace", "--all-targets", "--all-features",
        "--", "-D", "warnings"
    ]),
    ("Frontend coverage", NPM + ["run", "coverage:frontend"] + QUALITY),
    ("Rust coverage", NPM + ["run", "coverage:rust"] + QUALITY),
    ("Python coverage", NPM + ["run", "coverage:python"] + QUALITY),
    ("Cppcheck", NPM + ["run", "analyze:cpp"] + QUALITY),
    ("Security", NPM + ["run", "security:force"] + QUALITY),
    ("Normalize reports", NPM + ["run", "coverage:normalize"] + QUALITY),
]


def run_checks():
    REPORTS.mkdir(parents=True, exist_ok=True)

    results = [
        {
            "name": name,
            "status": "waiting",
            "exit_code": None,
            "duration": 0,
        }
        for name, _ in CHECKS
    ]

    destination = REPORTS / "preview-checks.json"
    temporary = destination.with_suffix(".tmp")
    lock = threading.Lock()

    def publish():
        temporary.write_text(json.dumps(results, indent=2))
        temporary.replace(destination)

    def update(index, **values):
        with lock:
            results[index].update(values)
            publish()

    def execute(index):
        name, command = CHECKS[index]

        print(f"\\n===== START: {name} =====", flush=True)

        update(index, status="running")
        started = time.monotonic()

        try:
            process = subprocess.run(
                command,
                cwd=ROOT,
                stdin=subprocess.DEVNULL,
                check=False,
            )
            code = process.returncode
        except OSError as error:
            print(error, flush=True)
            code = 127

        duration = round(time.monotonic() - started, 2)

        update(
            index,
            status="passed" if code == 0 else "failed",
            exit_code=code,
            duration=duration,
        )

        print(
            f"===== END: {name} | "
            f"exit={code} | {duration}s =====",
            flush=True,
        )

    def execute_group(names):
        indexes = {
            name: index
            for index, (name, _) in enumerate(CHECKS)
        }

        for name in names:
            execute(indexes[name])

    groups = [
        [
            "Rust formatting",
            "Clippy",
            "Rust tests",
            "Rust coverage",
            "Python tests",
            "Python coverage",
            "Security",
        ],
        [
            "ESLint",
            "Prettier",
            "TypeScript",
            "Frontend unit tests",
            "React component tests",
            "Frontend coverage",
        ],
        [
            "Playwright",
            "Container tests",
            "Toolchains",
        ],
        [
            "Cppcheck",
        ],
    ]

    expected = {
        name for name, _ in CHECKS
        if name != "Normalize reports"
    }

    assigned = [
        name for group in groups for name in group
    ]

    if set(assigned) != expected or len(assigned) != len(expected):
        raise RuntimeError("Invalid parallel check groups")

    publish()

    workers = max(
        1,
        min(4, int(os.environ.get("QUALITY_WORKERS", "4")))
    )

    print(
        f"Quality checks: {workers} parallel groups",
        flush=True,
    )

    with ThreadPoolExecutor(max_workers=workers) as executor:
        futures = [
            executor.submit(execute_group, group)
            for group in groups
        ]

        for future in futures:
            future.result()

    # Normalize only after all report writers finish.
    for index, (name, _) in enumerate(CHECKS):
        if name == "Normalize reports":
            execute(index)

    print("\\nAll quality checks finished.", flush=True)


def serve(minimum_mtime):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/":
                data = (DASHBOARD / "index.html").read_bytes()
                content_type = "text/html; charset=utf-8"
            elif self.path == "/api/report":
                data = json.dumps(
                    build_report(REPORTS, minimum_mtime)
                ).encode("utf-8")
                content_type = "application/json; charset=utf-8"
            else:
                self.send_error(404)
                return

            self.send_response(200)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 9090), Handler) as server:
        url = "http://localhost:9090"

        print(f"\nQuality Dashboard: {url}", flush=True)
        print("Press Ctrl+C to stop.", flush=True)

        if os.environ.get("CI") != "true":
            webbrowser.open(url)

        try:
            server.serve_forever()
        except KeyboardInterrupt:
            print("\nDashboard stopped.", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--serve-only", action="store_true")
    args = parser.parse_args()

    started = 0 if args.serve_only else time.time()

    if not args.serve_only:
        worker = threading.Thread(
            target=run_checks,
            daemon=True,
        )
        worker.start()

    serve(started)
