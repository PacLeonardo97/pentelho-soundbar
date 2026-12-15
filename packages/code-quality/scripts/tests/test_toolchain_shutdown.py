"""Regression tests for toolchain process shutdown."""

import json
import os
import pty
import select
import termios
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[4]
TOOLCHAIN = ROOT / "scripts/toolchain.sh"

READY_TIMEOUT = 30
SHUTDOWN_TIMEOUT = 45
SIGNAL_INTERVAL = 0.05

WORKER = """
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

mode = sys.argv[1]
ready = Path(sys.argv[2])
child = None

def shutdown(signum, frame):
    if mode == "resistant":
        return

    if mode == "leader-exits":
        sys.exit(0)

    if child is not None:
        child.wait(timeout=10)

    sys.exit(0)

signal.signal(signal.SIGINT, shutdown)
signal.signal(signal.SIGTERM, shutdown)

if mode in ("descendant", "leader-exits"):
    child_code = (
        "import signal,time;"
        "signal.signal(signal.SIGINT,signal.SIG_IGN);"
        "signal.signal(signal.SIGTERM,signal.SIG_IGN);"
        "time.sleep(120)"
        if mode == "leader-exits"
        else "import time;time.sleep(120)"
    )

    child = subprocess.Popen(
        [sys.executable, "-c", child_code]
    )

    time.sleep(0.3)

ready.write_text(json.dumps({
    "pid": os.getpid(),
    "pgid": os.getpgid(0),
    "child": child.pid if child else None,
}))

while True:
    time.sleep(0.1)
"""


def process_exists(pid):
    if pid is None:
        return False

    result = subprocess.run(
        ["ps", "-p", str(pid), "-o", "stat="],
        capture_output=True,
        text=True,
        check=False,
    )

    state = result.stdout.strip()

    return bool(state) and not state.startswith("Z")


def group_exists(pgid):
    try:
        os.killpg(pgid, 0)
    except ProcessLookupError:
        return False

    return True


@unittest.skipUnless(
    os.name == "posix",
    "POSIX process groups required",
)
class ToolchainShutdownTests(unittest.TestCase):
    """Exercise the real toolchain wrapper."""

    def wait_until(self, predicate, timeout):
        deadline = time.monotonic() + timeout

        while time.monotonic() < deadline:
            if predicate():
                return True

            time.sleep(0.05)

        return predicate()

    def run_shutdown_case(
        self,
        signals,
        mode="normal",
        suspend=False,
    ):
        with tempfile.TemporaryDirectory(
            prefix="soundbot-shutdown-"
        ) as directory:
            directory = Path(directory)
            worker = directory / "worker.py"
            ready = directory / "ready.json"
            log = directory / "execution.log"

            worker.write_text(WORKER)

            environment = os.environ.copy()
            environment["TMPDIR"] = str(directory)

            metadata = {}
            supervisor = None

            with log.open("w") as output:
                try:
                    supervisor = subprocess.Popen(
                        [
                            "bash",
                            str(TOOLCHAIN),
                            "exec",
                            "python",
                            "python3",
                            str(worker),
                            mode,
                            str(ready),
                        ],
                        cwd=ROOT,
                        env=environment,
                        stdin=subprocess.DEVNULL,
                        stdout=output,
                        stderr=subprocess.STDOUT,
                        start_new_session=True,
                    )

                    self.assertTrue(
                        self.wait_until(
                            lambda: (
                                ready.exists()
                                or supervisor.poll() is not None
                            ),
                            READY_TIMEOUT,
                        ),
                        "Worker readiness timed out",
                    )

                    self.assertTrue(
                        ready.exists(),
                        "Worker exited before readiness",
                    )

                    metadata = json.loads(ready.read_text())

                    worker_pid = metadata["pid"]
                    worker_group = metadata["pgid"]

                    self.assertNotEqual(
                        worker_group,
                        os.getpgrp(),
                    )

                    self.assertNotEqual(
                        worker_group,
                        supervisor.pid,
                    )

                    if suspend:
                        os.killpg(
                            worker_group,
                            signal.SIGSTOP,
                        )

                    started = time.monotonic()

                    for signum in signals:
                        if supervisor.poll() is not None:
                            break

                        try:
                            supervisor.send_signal(signum)
                        except ProcessLookupError:
                            break

                        time.sleep(SIGNAL_INTERVAL)

                    status = supervisor.wait(
                        timeout=SHUTDOWN_TIMEOUT
                    )

                    elapsed = time.monotonic() - started

                    expected = 128 + int(signals[0])

                    self.assertEqual(
                        status,
                        expected,
                        "First shutdown signal must determine exit status",
                    )

                    self.assertTrue(
                        self.wait_until(
                            lambda: not group_exists(
                                worker_group
                            ),
                            5,
                        ),
                        "Worker process group survived shutdown",
                    )

                    self.assertFalse(
                        process_exists(worker_pid),
                        "Worker survived shutdown",
                    )

                    self.assertFalse(
                        process_exists(metadata["child"]),
                        "Descendant survived shutdown",
                    )

                    self.assertFalse(
                        group_exists(supervisor.pid),
                        "Supervisor group or watchdog survived",
                    )

                    self.assertFalse(
                        list(directory.glob("soundbot-tools.*")),
                        "Temporary toolchain dispatch survived",
                    )

                    if mode not in (
                        "resistant",
                        "leader-exits",
                    ):
                        self.assertLess(
                            elapsed,
                            10,
                            "Graceful shutdown took too long",
                        )

                    print(
                        f"\nmode={mode} "
                        f"signals={len(signals)} "
                        f"exit={status} "
                        f"elapsed={elapsed:.2f}s",
                        flush=True,
                    )

                except Exception:
                    print(
                        "\n--- SUBPROCESS OUTPUT ---",
                        flush=True,
                    )

                    print(
                        log.read_text(errors="replace"),
                        flush=True,
                    )

                    raise

                finally:
                    groups = []

                    if metadata.get("pgid"):
                        groups.append(metadata["pgid"])

                    if supervisor is not None:
                        groups.append(supervisor.pid)

                    for pgid in groups:
                        if pgid == os.getpgrp():
                            continue

                        try:
                            os.killpg(
                                pgid,
                                signal.SIGKILL,
                            )
                        except ProcessLookupError:
                            pass

                    if supervisor is not None:
                        supervisor.wait(timeout=10)

    def run_terminal_case(self, signum=None, terminal_interrupt=False, child_status=0, suspend=False, repeated=False):
        with tempfile.TemporaryDirectory(prefix="soundbot-pty-") as directory:
            ready = Path(directory) / "ready.json"
            received = Path(directory) / "received"
            worker = Path(directory) / "interactive.py"
            worker.write_text("""
import json,os,signal,sys,termios,time
from pathlib import Path
ready,received=map(Path,sys.argv[1:])
def stop(signum,frame):
    received.write_text(str(signum))
    sys.exit(0)
for sig in (signal.SIGINT,signal.SIGTERM,signal.SIGHUP):
    signal.signal(sig,stop)
# Reading can initially receive SIGTTIN; the wrapper must transfer and resume.
line=sys.stdin.readline()
assert line == "keyboard input\\n", repr(line)
ready.write_text(json.dumps({"pid":os.getpid(),"group":os.getpgrp(),"foreground":os.tcgetpgrp(0)}))
# Deliberately change terminal state; wrapper must restore it on every exit.
attributes=termios.tcgetattr(0)
attributes[3] &= ~termios.ECHO
termios.tcsetattr(0,termios.TCSANOW,attributes)
while True:
    time.sleep(.05)
""")
            worker.write_text(worker.read_text().replace("sys.exit(0)", f"sys.exit({child_status})"))
            pid, fd = pty.fork()
            if pid == 0:
                for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
                    signal.signal(sig, signal.SIG_DFL)
                os.execv("/bin/bash", ["bash", str(TOOLCHAIN), "exec", "python", sys.executable, str(worker), str(ready), str(received)])
            original = termios.tcgetattr(fd)
            output = bytearray()
            metadata = {}
            reaped = False
            try:
                os.write(fd, b"keyboard input\n")
                def drain():
                    if select.select([fd], [], [], 0)[0]:
                        try:
                            output.extend(os.read(fd, 65536))
                        except OSError:
                            pass
                def started():
                    drain()
                    return ready.exists()
                self.assertTrue(self.wait_until(started, 15), output.decode(errors="replace"))
                metadata = json.loads(ready.read_text())
                self.assertEqual(metadata["group"], metadata["foreground"])
                time.sleep(.15)
                self.assertEqual(os.tcgetpgrp(fd), metadata["group"])
                if suspend:
                    os.killpg(metadata["group"], signal.SIGSTOP)
                if terminal_interrupt:
                    os.write(fd, b"\x03")
                else:
                    os.kill(pid, signum)
                    if repeated:
                        self.assertTrue(self.wait_until(received.exists, 3))
                        for additional in (signal.SIGINT, signal.SIGHUP, signal.SIGTERM) * 3:
                            try:
                                os.kill(pid, additional)
                            except ProcessLookupError:
                                break
                            time.sleep(.01)
                result = []
                def exited():
                    drain()
                    waited, status = os.waitpid(pid, os.WNOHANG)
                    if waited:
                        result.append(os.waitstatus_to_exitcode(status))
                    return bool(result)
                self.assertTrue(self.wait_until(exited, 10), output.decode(errors="replace"))
                reaped = True
                self.assertEqual(result[0], child_status if child_status else (0 if terminal_interrupt else 128 + signum))
                self.assertEqual(int(received.read_text()), signal.SIGINT if terminal_interrupt else signum)
                self.assertEqual(termios.tcgetattr(fd), original)
                self.assertFalse(process_exists(metadata["pid"]))
            finally:
                for group in (metadata.get("group"), pid):
                    if group:
                        try:
                            os.killpg(group, signal.SIGKILL)
                        except ProcessLookupError:
                            pass
                if not reaped:
                    os.waitpid(pid, 0)
                os.close(fd)

    def test_terminal_keyboard_and_native_ctrl_c(self):
        self.run_terminal_case(terminal_interrupt=True)

    def test_terminal_external_sigint(self):
        self.run_terminal_case(signal.SIGINT)

    def test_terminal_external_sigterm(self):
        self.run_terminal_case(signal.SIGTERM)

    def test_terminal_repeated_mixed_signals(self):
        self.run_terminal_case(signal.SIGTERM, repeated=True)

    def test_terminal_suspended_child(self):
        self.run_terminal_case(signal.SIGTERM, suspend=True)

    def test_terminal_preserves_application_error(self):
        self.run_terminal_case(signal.SIGTERM, child_status=23)

    def test_terminal_external_sighup(self):
        self.run_terminal_case(signal.SIGHUP)

    def test_single_sigint(self):
        self.run_shutdown_case([signal.SIGINT])

    def test_two_sigint(self):
        self.run_shutdown_case([signal.SIGINT] * 2)

    def test_five_sigint(self):
        self.run_shutdown_case([signal.SIGINT] * 5)

    def test_ten_sigint(self):
        self.run_shutdown_case([signal.SIGINT] * 10)

    def test_twenty_sigint(self):
        self.run_shutdown_case([signal.SIGINT] * 20)

    def test_mixed_signals(self):
        self.run_shutdown_case(
            [signal.SIGTERM, signal.SIGINT] * 10,
            mode="descendant",
        )

    def test_suspended_worker(self):
        self.run_shutdown_case(
            [signal.SIGTERM] * 5,
            suspend=True,
        )

    def test_resistant_worker(self):
        self.run_shutdown_case(
            [signal.SIGTERM, signal.SIGINT] * 10,
            mode="resistant",
        )

    def test_leader_exits_before_descendant(self):
        self.run_shutdown_case(
            [signal.SIGTERM] * 10,
            mode="leader-exits",
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
