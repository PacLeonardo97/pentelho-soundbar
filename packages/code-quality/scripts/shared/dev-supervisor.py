"""Supervise local development sessions."""

import fcntl
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[4]
QUALITY = ROOT / "packages/code-quality"
CACHE = QUALITY / ".cache"
LOCK = CACHE / "development-session.lock"

DEVELOPMENT_SHUTDOWN_TIMEOUT = 40


def log(message):
    print(f"[Development Supervisor] {message}", flush=True)


def supervise(owner_fd=None):
    CACHE.mkdir(parents=True, exist_ok=True)

    with LOCK.open("a+") as lock:
        try:
            fcntl.flock(
                lock.fileno(),
                fcntl.LOCK_EX | fcntl.LOCK_NB,
            )
        except BlockingIOError:
            log("Another development session is active.")
            return 1

        requested_signal = None
        development = None

        def request_shutdown(signum, _frame):
            nonlocal requested_signal

            if requested_signal is not None:
                return

            requested_signal = signum

            if development is not None:
                try:
                    development.send_signal(signum)
                except ProcessLookupError:
                    pass

        for signum in (
            signal.SIGINT,
            signal.SIGTERM,
            signal.SIGHUP,
        ):
            signal.signal(signum, request_shutdown)

        if owner_fd is not None:
            def monitor_owner():
                try:
                    while os.read(owner_fd, 4096):
                        pass
                finally:
                    os.close(owner_fd)

                os.kill(os.getpid(), signal.SIGTERM)

            threading.Thread(
                target=monitor_owner,
                name="session-owner-monitor",
                daemon=True,
            ).start()

        status = 1

        if requested_signal is None:
            development = subprocess.Popen(
                [
                    "bash",
                    "scripts/toolchain.sh",
                    "exec",
                    "node",
                    "node_modules/.bin/turbo",
                    "run",
                    "dev",
                    "--ui=tui",
                ],
                cwd=ROOT,
            )

            if requested_signal is not None:
                try:
                    development.send_signal(
                        requested_signal
                    )
                except ProcessLookupError:
                    pass

            deadline = None
            while development.poll() is None:
                if requested_signal is not None:
                    if deadline is None:
                        deadline = time.monotonic() + DEVELOPMENT_SHUTDOWN_TIMEOUT
                    if time.monotonic() >= deadline:
                        log("Development wrapper did not stop within its shutdown budget.")
                        development.kill()
                        break
                time.sleep(0.05)
            status = development.wait(timeout=5)

        if requested_signal is not None and (development is None or not 1 <= status <= 125):
            status = 128 + requested_signal

        if status < 0:
            return 128 + abs(status)

        return status



def run_session():
    """Keep development supervision alive after owner termination."""
    read_fd, write_fd = os.pipe()
    monitor = None
    requested_signal = None

    def forward_signal(signum, _frame):
        nonlocal requested_signal

        if requested_signal is not None:
            return

        requested_signal = signum

        if monitor is not None:
            try:
                monitor.send_signal(signum)
            except ProcessLookupError:
                pass

    for signum in (
        signal.SIGINT,
        signal.SIGTERM,
        signal.SIGHUP,
    ):
        signal.signal(signum, forward_signal)

    try:
        monitor = subprocess.Popen(
            [
                sys.executable,
                "-B",
                str(Path(__file__).resolve()),
                "--session-monitor",
                str(read_fd),
            ],
            cwd=ROOT,
            pass_fds=(read_fd,),
        )

        os.close(read_fd)
        read_fd = None

        if requested_signal is not None:
            try:
                monitor.send_signal(requested_signal)
            except ProcessLookupError:
                pass

        status = monitor.wait()

        if status < 0:
            return 128 + abs(status)

        return status

    finally:
        os.close(write_fd)

        if read_fd is not None:
            os.close(read_fd)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--session-monitor":
        raise SystemExit(supervise(owner_fd=int(sys.argv[2])))

    raise SystemExit(run_session())
