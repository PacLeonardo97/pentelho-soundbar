"""Interrupt the real Python runner while its Cargo Watch fixture is active."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[4]


class RunnerInterruptionTests(unittest.TestCase):
    def test_sigterm_during_cargo_watch_cleans_fixture(self):
        with tempfile.TemporaryDirectory(prefix='soundbot-runner-interrupt-') as directory:
            directory = Path(directory)
            ready = directory / 'ready'
            code = '''
import importlib.util,sys,unittest
from pathlib import Path
root,ready=map(Path,sys.argv[1:])
sys.path.insert(0,str(root/'scripts/tests'))
import test_toolchain_integration as integration
original=integration.eventually
def observed(*args,**kwargs):
    original(*args,**kwargs)
    ready.write_text('cargo watch running')
integration.eventually=observed
spec=importlib.util.spec_from_file_location('runner',root/'packages/code-quality/scripts/shared/run-python-tests.py')
runner=importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)
runner.discover=lambda:unittest.TestSuite([integration.DevelopmentIntegrationTests('test_cargo_watch_reloads_isolated_source')])
raise SystemExit(runner.main())
'''
            with (directory / 'runner.log').open('w') as output:
                process = subprocess.Popen([sys.executable, '-B', '-c', code, str(ROOT), str(ready)],
                                           env={**os.environ, 'TMPDIR': str(directory)},
                                           stdout=output, stderr=output)
                try:
                    deadline = time.monotonic() + 25
                    while not ready.exists() and process.poll() is None and time.monotonic() < deadline:
                        time.sleep(.05)
                    self.assertTrue(ready.exists(), (directory / 'runner.log').read_text())
                    process.send_signal(signal.SIGTERM)
                    self.assertEqual(process.wait(timeout=40), 143)
                    processes = subprocess.run(['ps', '-axo', 'pid=,command='], capture_output=True, text=True, check=True)
                    self.assertNotIn(str(directory) + '/soundbot-integration-', processes.stdout)
                finally:
                    if process.poll() is None:
                        process.kill()
                    process.wait(timeout=5)


if __name__ == '__main__':
    unittest.main()
