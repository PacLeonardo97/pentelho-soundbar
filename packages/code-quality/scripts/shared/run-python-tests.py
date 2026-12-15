"""Discover and execute all project Python test suites."""

import signal
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[4]

TEST_DIRECTORIES = (
    ROOT / "scripts/tests",
    ROOT / "packages/code-quality/scripts/tests",
)


class TestInterrupted(BaseException):
    """Interrupt the complete test run."""

    def __init__(self, signum):
        self.signum = signum
        super().__init__(f"Test run interrupted: {signum}")


def interrupt(signum, _frame):
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    raise TestInterrupted(signum)


class ManagedTestResult(unittest.TextTestResult):
    """Stop scheduling tests after an external interruption."""

    interruption_signal = None

    def addError(self, test, err):
        super().addError(test, err)

        signum = getattr(err[1], "signum", None)

        if signum in (signal.SIGINT, signal.SIGTERM):
            if self.interruption_signal is None:
                self.interruption_signal = signum

            self.stop()


def discover():
    suite = unittest.TestSuite()

    for directory in TEST_DIRECTORIES:
        if not directory.is_dir():
            raise RuntimeError(
                f"Test directory missing: {directory}"
            )

        loader = unittest.TestLoader()

        discovered = loader.discover(
            start_dir=str(directory),
            pattern="test_*.py",
        )

        count = discovered.countTestCases()

        print(
            f"[Tests] {directory.relative_to(ROOT)}: "
            f"{count} tests",
            flush=True,
        )

        if count == 0:
            raise RuntimeError(
                f"No tests discovered in {directory}"
            )

        suite.addTests(discovered)

    return suite


def main():
    for signum in (signal.SIGINT, signal.SIGTERM):
        signal.signal(signum, interrupt)

    try:
        suite = discover()

        print(
            f"[Tests] Total: {suite.countTestCases()}",
            flush=True,
        )

        result = unittest.TextTestRunner(
            verbosity=2,
            resultclass=ManagedTestResult,
        ).run(suite)

        if result.interruption_signal is not None:
            return 128 + result.interruption_signal

        return 0 if result.wasSuccessful() else 1

    except TestInterrupted as error:
        return 128 + error.signum


if __name__ == "__main__":
    raise SystemExit(main())
