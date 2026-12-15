"""Real Make/Turbo and watcher smoke tests against isolated fixtures only."""
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import shutil
import signal
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]


class IntegrationInterrupted(BaseException):
    def __init__(self, signum):
        self.signum = signum
        super().__init__(f"Integration interrupted by signal {signum}")


def interrupt_test(signum, _frame):
    # Do not allow repeated signals to interrupt cleanup.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    raise IntegrationInterrupted(signum)


def stop_process(process):
    if process.poll() is not None:
        return

    try:
        process.send_signal(signal.SIGTERM)
    except ProcessLookupError:
        pass

    try:
        process.wait(timeout=35)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)
        raise AssertionError(
            "Integration subprocess required forced termination"
        )


def eventually(predicate, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(.05)
    raise AssertionError('Timed out waiting for isolated development process')


class DevelopmentIntegrationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='soundbot-integration-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

        for signum in (signal.SIGINT, signal.SIGTERM):
            previous = signal.signal(signum, interrupt_test)
            self.addCleanup(signal.signal, signum, previous)

    def test_make_turbo_tui_concurrency_environment_and_ctrl_c(self):
        for name in [
            'Makefile',
            'mise.toml',
            'turbo.json',
            'scripts/toolchain.sh',
            'packages/code-quality/scripts/shared/dev-supervisor.py',
        ]:
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / name, target)
        (self.root / 'package.json').write_text(json.dumps({'name': 'toolchain-fixture', 'private': True, 'packageManager': json.loads((ROOT / 'package.json').read_text())['packageManager'], 'workspaces': ['apps/*']}))
        (self.root / 'package-lock.json').write_text(json.dumps({'name': 'toolchain-fixture', 'lockfileVersion': 3, 'packages': {'': {'name': 'toolchain-fixture', 'workspaces': ['apps/*']}, 'apps/web': {'name': '@soundbot/web'}, 'apps/server-rust': {'name': '@soundbot/server-rust'}}}))
        (self.root / 'worker.mjs').write_text('''import {writeFileSync} from 'node:fs';
const name = process.argv[2];
writeFileSync(`../../seen-${name}.json`, JSON.stringify({env: process.env.SOUNDBOT_FIXTURE, path: process.env.PATH, started: Date.now(), pid: process.pid}));
process.on('SIGINT', () => {writeFileSync(`../../stopped-${name}`, 'INT'); process.exit(0)});
process.on('SIGTERM', () => {writeFileSync(`../../stopped-${name}`, 'TERM'); process.exit(0)});
setInterval(() => {}, 1000);
''')
        for name in ['web', 'server-rust']:
            target = self.root / 'apps' / name
            target.mkdir(parents=True)
            (target / 'package.json').write_text(json.dumps({'name': '@soundbot/' + name, 'private': True, 'scripts': {'dev': 'bash ../../scripts/toolchain.sh exec node node ../../worker.mjs ' + name}}))
        bin_dir = self.root / 'node_modules/.bin'
        bin_dir.mkdir(parents=True)
        (bin_dir / 'turbo').symlink_to(ROOT / 'node_modules/.bin/turbo')
        # Local development must not invoke container infrastructure.
        fake_bin = self.root / 'fixture-bin'
        fake_bin.mkdir()

        docker = fake_bin / 'docker'
        docker.write_text(
            "\n".join([
                "#!/bin/bash",
                'printf "%s\\n" "$*" >> "$(dirname "$0")/docker-calls.log"',
                'exit 99',
            ]) + "\n"
        )
        docker.chmod(0o700)

        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(self.root)
            os.execvpe('make', ['make'], {**os.environ, 'SOUNDBOT_FIXTURE': 'preserved', 'PATH': str(fake_bin) + os.pathsep + os.environ['PATH'], 'TERM': 'xterm-256color', 'TURBO_TELEMETRY_DISABLED': '1'})
        os.set_blocking(fd, False)
        output = bytearray()
        stopped = False
        try:
            def ready():
                for _ in range(20):
                    if not select.select([fd], [], [], 0)[0]:
                        break
                    try:
                        output.extend(os.read(fd, 65536))
                    except OSError:
                        break
                return all((self.root / f'seen-{name}.json').exists() for name in ['web', 'server-rust'])
            try:
                eventually(ready)
            except AssertionError:
                self.fail(output.decode(errors="replace"))
            starts = []
            for name in ['web', 'server-rust']:
                data = json.loads((self.root / f'seen-{name}.json').read_text())
                self.assertEqual(data['env'], 'preserved')
                self.assertIn('soundbot-tools.', data['path'])
                starts.append(data['started'])
            self.assertLess(abs(starts[0] - starts[1]), 5000)
            os.write(fd, b'\x03')
            result = []
            def exited():
                ready()
                waited, status = os.waitpid(pid, os.WNOHANG)
                if waited:
                    result.append(status)
                return bool(waited)
            eventually(exited)
            stopped = True

            diagnostic = output.decode(errors="replace")

            self.assertTrue(
                all(
                    (self.root / f"stopped-{name}").exists()
                    for name in ("web", "server-rust")
                ),
                diagnostic,
            )

            # Turbo handles terminal Ctrl+C cooperatively and
            # returns zero after shutting down its tasks.
            self.assertEqual(
                os.waitstatus_to_exitcode(result[0]),
                0,
                diagnostic,
            )

            lock_path = (
                self.root
                / "packages/code-quality/.cache/development-session.lock"
            )

            self.assertTrue(lock_path.is_file(), diagnostic)

            with lock_path.open("a+") as lock:
                fcntl.flock(
                    lock.fileno(),
                    fcntl.LOCK_EX | fcntl.LOCK_NB,
                )

            for name in ("web", "server-rust"):
                data = json.loads(
                    (self.root / f"seen-{name}.json").read_text()
                )

                with self.assertRaises(ProcessLookupError):
                    os.kill(data["pid"], 0)

            calls = fake_bin / "docker-calls.log"

            self.assertFalse(
                calls.exists(),
                "Local development invoked container infrastructure.",
            )
        finally:
            try:
                if not stopped:
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass

                    def reaped():
                        try:
                            waited, _status = os.waitpid(pid, os.WNOHANG)
                            return bool(waited)
                        except ChildProcessError:
                            return True

                    eventually(reaped, timeout=40)
            finally:
                os.close(fd)

    def test_cargo_watch_reloads_isolated_source(self):
        (self.root / 'Cargo.toml').write_text('[package]\nname = "watch-fixture"\nversion = "0.1.0"\nedition = "2024"\n')
        (self.root / 'src').mkdir()
        source = self.root / 'src/lib.rs'
        source.write_text('// first\n')
        marker = self.root / 'reloads'
        with (self.root / 'watch.log').open('w+') as log:
            command = ['bash', str(ROOT / 'scripts/toolchain.sh'), 'exec', 'watch', 'cargo', 'watch', '--no-vcs-ignores', '--watch', str(source), '--delay', '0.1', '--shell', f'echo reload >> "{marker}"']
            process = subprocess.Popen(command, cwd=self.root, stdout=log, stderr=log, start_new_session=True)
            try:
                eventually(lambda: marker.exists())
                time.sleep(.5)
                source.write_text('// changed\n')
                eventually(lambda: marker.read_text().count('reload') >= 2)
                process.send_signal(signal.SIGINT)
                process.wait(timeout=35)
            except AssertionError:
                log.flush()
                self.fail((self.root / 'watch.log').read_text())
            finally:
                stop_process(process)

    def test_vite_hmr_on_isolated_html(self):
        html = self.root / 'index.html'
        html.write_text('<html><body>first</body></html>')
        runner = self.root / 'hmr.mjs'
        vite = json.dumps(str(ROOT / 'node_modules/vite/dist/node/index.js'))
        runner.write_text("import {createServer} from " + vite + ";\n" + r"""
import {writeFileSync} from 'node:fs';
const server = await createServer({root: process.cwd(), configFile: false, server: {host: '127.0.0.1', port: 0}});
await server.listen();
let socket;
try {
  const port = server.httpServer.address().port;
  const response = await fetch(`http://127.0.0.1:${port}/`);
  if (!(await response.text()).includes('first')) throw Error('Initial HTML missing');
  socket = new WebSocket(`ws://127.0.0.1:${port}/?token=${server.config.webSocketToken}`, 'vite-hmr');
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, {once: true});
    socket.addEventListener('error', reject, {once: true});
    setTimeout(() => reject(Error('WebSocket timeout')), 10000).unref();
  });
  const reload = new Promise((resolve, reject) => {
    socket.addEventListener('message', event => {
      if (JSON.parse(event.data).type === 'full-reload') resolve();
    });
    setTimeout(() => reject(Error('HMR timeout')), 10000).unref();
  });
  await new Promise(resolve => setTimeout(resolve, 300));
  writeFileSync('index.html', '<html><body>updated</body></html>');
  await reload;
  const updated = await fetch(`http://127.0.0.1:${port}/`);
  if (!(await updated.text()).includes('updated')) throw Error('Updated HTML missing');
} finally {
  socket?.close();
  await server.close();
}
""")
        process = subprocess.Popen(
            ['bash', str(ROOT / 'scripts/toolchain.sh'),
             'exec', 'node', 'node', str(runner)],
            cwd=self.root,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        try:
            stdout, stderr = process.communicate(timeout=30)
            self.assertEqual(process.returncode, 0, stdout + stderr)
        finally:
            stop_process(process)
