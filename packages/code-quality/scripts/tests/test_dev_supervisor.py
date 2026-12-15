"""Regression tests for local development supervision."""

import fcntl
import importlib.util
import signal
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch


QUALITY = Path(__file__).resolve().parents[2]
SUPERVISOR = QUALITY / "scripts/shared/dev-supervisor.py"

SPEC = importlib.util.spec_from_file_location(
    "dev_supervisor",
    SUPERVISOR,
)

MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class SupervisorTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)

        self.cache = Path(temporary.name)
        self.lock = self.cache / "development-session.lock"

        for name, value in (
            ("CACHE", self.cache),
            ("LOCK", self.lock),
        ):
            patcher = patch.object(MODULE, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

        for signum in (
            signal.SIGINT,
            signal.SIGTERM,
            signal.SIGHUP,
        ):
            previous = signal.getsignal(signum)
            self.addCleanup(signal.signal, signum, previous)

    def assert_lock_available(self):
        with self.lock.open("a+") as lock:
            fcntl.flock(
                lock.fileno(),
                fcntl.LOCK_EX | fcntl.LOCK_NB,
            )

    def exercise(self, status=0, signum=None):
        child = Mock()
        child.wait.return_value = status

        if signum is None:
            child.poll.return_value = status
        else:
            def interrupt():
                handler = signal.getsignal(signum)
                handler(signum, None)
                return status

            child.poll.side_effect = interrupt

        with patch.object(
            MODULE.subprocess,
            "Popen",
            return_value=child,
        ) as spawn:
            result = MODULE.supervise()

        spawn.assert_called_once_with(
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
            cwd=MODULE.ROOT,
        )

        child.wait.assert_called_once_with(timeout=5)

        if signum is not None:
            child.send_signal.assert_called_once_with(signum)
        else:
            child.send_signal.assert_not_called()

        self.assert_lock_available()

        return result

    def test_successful_exit(self):
        self.assertEqual(self.exercise(), 0)

    def test_child_failure_is_preserved(self):
        self.assertEqual(self.exercise(status=7), 7)

    def test_negative_signal_status(self):
        self.assertEqual(
            self.exercise(status=-signal.SIGTERM),
            143,
        )

    def test_sigint_forwarding(self):
        self.assertEqual(
            self.exercise(signum=signal.SIGINT),
            130,
        )

    def test_sigterm_forwarding(self):
        self.assertEqual(
            self.exercise(signum=signal.SIGTERM),
            143,
        )

    def test_sighup_forwarding(self):
        self.assertEqual(
            self.exercise(signum=signal.SIGHUP),
            129,
        )

    def test_failure_during_interruption(self):
        self.assertEqual(
            self.exercise(status=7, signum=signal.SIGINT),
            7,
        )

    def test_concurrent_session_is_rejected(self):
        with self.lock.open("a+") as lock:
            fcntl.flock(
                lock.fileno(),
                fcntl.LOCK_EX | fcntl.LOCK_NB,
            )

            with patch.object(
                MODULE.subprocess,
                "Popen",
            ) as spawn:
                self.assertEqual(MODULE.supervise(), 1)
                spawn.assert_not_called()

        self.assert_lock_available()

    def test_startup_failure_releases_lock(self):
        with patch.object(
            MODULE.subprocess,
            "Popen",
            side_effect=OSError("Simulated startup failure"),
        ):
            with self.assertRaises(OSError):
                MODULE.supervise()

        self.assert_lock_available()

    def test_shutdown_deadline(self):
        child = Mock()
        child.wait.return_value = -signal.SIGKILL

        def interrupt():
            handler = signal.getsignal(signal.SIGTERM)
            handler(signal.SIGTERM, None)
            return None

        child.poll.side_effect = interrupt

        with (
            patch.object(
                MODULE.subprocess,
                "Popen",
                return_value=child,
            ),
            patch.object(
                MODULE.time,
                "monotonic",
                side_effect=[0, 0, 41],
            ),
            patch.object(MODULE.time, "sleep"),
        ):
            self.assertEqual(MODULE.supervise(), 143)

        child.send_signal.assert_called_once_with(signal.SIGTERM)
        child.kill.assert_called_once()
        child.wait.assert_called_once_with(timeout=5)

        self.assert_lock_available()



class SessionRecoveryTests(unittest.TestCase):
    def test_owner_sigkill_preserves_lock_until_recovery(self):
        import os
        import shlex
        import shutil
        import subprocess
        import sys
        import time

        with tempfile.TemporaryDirectory(
            prefix="soundbot-session-recovery-"
        ) as directory:
            root = Path(directory)

            supervisor = (
                root
                / "packages/code-quality/scripts/shared/dev-supervisor.py"
            )

            supervisor.parent.mkdir(parents=True)
            shutil.copy2(SUPERVISOR, supervisor)

            scripts = root / "scripts"
            scripts.mkdir()

            (root / "worker.py").write_text("""
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

child = subprocess.Popen(
    [sys.executable, "-c", "import time; time.sleep(120)"],
    start_new_session=True,
)

def shutdown(signum, frame):
    Path("shutdown-started").touch()

    while not Path("allow-shutdown").exists():
        time.sleep(0.05)

    child.terminate()
    child.wait(timeout=5)

    Path("shutdown-completed").touch()
    sys.exit(0)

signal.signal(signal.SIGTERM, shutdown)

Path("descendant.pid").write_text(str(child.pid))
Path("monitor.pid").write_text(str(os.getppid()))
Path("worker.pid").write_text(str(os.getpid()))

while True:
    time.sleep(0.05)
""")

            (scripts / "toolchain.sh").write_text(
                "#!/bin/bash\n"
                f"exec {shlex.quote(sys.executable)} -B worker.py\n"
            )

            lock_path = (
                root
                / "packages/code-quality/.cache/development-session.lock"
            )

            def eventually(predicate, timeout=15):
                deadline = time.monotonic() + timeout

                while time.monotonic() < deadline:
                    if predicate():
                        return True

                    time.sleep(0.05)

                return predicate()

            def alive(pid):
                result = subprocess.run(
                    ["ps", "-p", str(pid), "-o", "stat="],
                    capture_output=True,
                    text=True,
                )

                state = result.stdout.strip()

                return bool(state) and not state.startswith("Z")

            def lock_available():
                if not lock_path.exists():
                    return False

                with lock_path.open("a+") as lock:
                    try:
                        fcntl.flock(
                            lock.fileno(),
                            fcntl.LOCK_EX | fcntl.LOCK_NB,
                        )
                        return True
                    except BlockingIOError:
                        return False

            command = [
                sys.executable,
                "-B",
                str(supervisor),
            ]

            owner = subprocess.Popen(
                command,
                cwd=root,
                stdin=subprocess.DEVNULL,
                start_new_session=True,
            )

            pids = {}

            try:
                self.assertTrue(eventually(
                    lambda: (root / "worker.pid").exists()
                ))

                for name in ("worker", "descendant", "monitor"):
                    pids[name] = int(
                        (root / f"{name}.pid").read_text()
                    )

                self.assertTrue(all(
                    alive(pid) for pid in pids.values()
                ))

                self.assertNotEqual(
                    os.getpgid(pids["worker"]),
                    os.getpgid(pids["descendant"]),
                )

                self.assertFalse(lock_available())

                owner.kill()

                self.assertEqual(
                    owner.wait(timeout=5),
                    -signal.SIGKILL,
                )

                self.assertTrue(eventually(
                    lambda: (root / "shutdown-started").exists()
                ))

                self.assertTrue(alive(pids["monitor"]))
                self.assertFalse(lock_available())

                second = subprocess.run(
                    command,
                    cwd=root,
                    stdin=subprocess.DEVNULL,
                    capture_output=True,
                    text=True,
                    timeout=5,
                )

                self.assertEqual(second.returncode, 1)
                self.assertFalse(lock_available())

                (root / "allow-shutdown").touch()

                self.assertTrue(eventually(
                    lambda: (root / "shutdown-completed").exists()
                ))

                for name, pid in pids.items():
                    self.assertTrue(
                        eventually(lambda: not alive(pid)),
                        f"{name} survived recovery",
                    )

                self.assertTrue(eventually(lock_available))

            finally:
                (root / "allow-shutdown").touch()

                if owner.poll() is None:
                    owner.kill()
                    owner.wait(timeout=5)

                for name in ("descendant", "worker", "monitor"):
                    marker_path = root / f"{name}.pid"

                    if name not in pids and marker_path.exists():
                        try:
                            pids[name] = int(marker_path.read_text())
                        except ValueError:
                            pass

                    pid = pids.get(name)

                    if pid is not None and alive(pid):
                        try:
                            os.kill(pid, signal.SIGKILL)
                        except ProcessLookupError:
                            pass


if __name__ == "__main__":
    unittest.main(verbosity=2)
