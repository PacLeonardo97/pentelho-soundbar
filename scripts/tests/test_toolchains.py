"""Isolated resolver tests: no host installs or global configuration changes."""
import importlib.util
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
VERSIONS = {'node': '24.20.0', 'npm': '11.19.0', 'rustc': '1.100.1', 'cargo': '1.100.1', 'rustfmt': '1.11.0', 'cargo-fmt': '1.11.0', 'cargo-clippy': '0.1.100', 'cargo-watch': '8.5.3', 'python3': '3.12.14'}


class ResolverTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='soundbot-test-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / 'scripts').mkdir()
        shutil.copy(ROOT / 'scripts/toolchain.sh', self.root / 'scripts')
        shutil.copy(ROOT / 'mise.toml', self.root)
        self.native, self.managed = self.root / 'native', self.root / 'managed'
        self.native.mkdir()
        self.managed.mkdir()
        # Do not leak any real host tools (including host Mise) into the tests.
        for name in ['sed', 'head', 'awk', 'dirname', 'mktemp', 'ln', 'chmod', 'rm', 'sh', 'bash', 'sleep']:
            (self.native / name).symlink_to(shutil.which(name))
        self.env = {**os.environ, 'PATH': str(self.native), 'TMPDIR': str(self.root)}
        for name in VERSIONS:
            self.tool(self.native, name)
            self.tool(self.managed, name)

    def write(self, path, body):
        path.write_text('#!/bin/bash\n' + body)
        path.chmod(0o755)

    def tool(self, folder, name, version=None):
        self.write(folder / name, f'echo "{ "Python" if name == "python3" else name } {version or VERSIONS[name]}"\n')

    def mise(self, installed=True):
        self.write(self.native / 'mise', f'''if [ "$1" = --version ]; then echo 2026.11.15; exit; fi
[ "$MISE_AUTO_INSTALL" = 0 ] || exit 90
[ "$MISE_EXEC_AUTO_INSTALL" = 0 ] || exit 91
[ "$3" = which ] || exit 92
{'echo ' + str(self.managed) + '/"$4"' if installed else 'exit 1'}
''')

    def run_tools(self, *args):
        return subprocess.run(['/bin/bash', str(self.root / 'scripts/toolchain.sh'), *args], env=self.env, capture_output=True, text=True)

    def test_all_native(self):
        result = self.run_tools('check', 'all')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn('provider=mise', result.stderr)

    def test_frontend_tools_replace_incompatible_host_versions(self):
        local = self.root / 'apps/web/node_modules/.bin'
        local.mkdir(parents=True)
        self.tool(self.native, 'node', '24.23.0')
        self.tool(self.native, 'npm', '12.2.3')
        self.tool(local, 'node', '24.20.0')
        self.tool(local, 'npm', '11.19.0')
        result = self.run_tools('check', 'node')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('node | required=24.20.0 | found=24.20.0 | provider=workspace', result.stderr)
        self.assertIn('npm | required=11.19.0 | found=11.19.0 | provider=workspace', result.stderr)

    def test_frontend_tools_do_not_replace_compatible_path(self):
        local = self.root / 'apps/web/node_modules/.bin'
        local.mkdir(parents=True)
        self.tool(local, 'node')
        self.tool(local, 'npm')
        result = self.run_tools('check', 'node')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn('provider=workspace', result.stderr)

    def test_incompatible_frontend_tools_are_rejected(self):
        local = self.root / 'apps/web/node_modules/.bin'
        local.mkdir(parents=True)
        self.tool(self.native, 'node', '24.23.0')
        self.tool(local, 'node', '24.23.0')
        result = self.run_tools('check', 'node')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('INCOMPATIBLE', result.stderr)

    def test_all_mise_and_no_auto_install(self):
        self.mise()
        for name in VERSIONS:
            (self.native / name).unlink()
        result = self.run_tools('check', 'all')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr.count('provider=mise'), len(VERSIONS))

    def test_each_incompatible_and_missing_tool(self):
        for name in VERSIONS:
            with self.subTest(name=name):
                group = 'node' if name in ('node', 'npm') else 'python' if name == 'python3' else 'watch'
                self.tool(self.native, name, '0.0.1')
                self.assertNotEqual(self.run_tools('check', group).returncode, 0)
                self.mise()
                result = self.run_tools('check', group)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f'{name} | required=', result.stderr)
                (self.native / name).unlink()
                self.assertEqual(self.run_tools('check', group).returncode, 0)
                self.tool(self.native, name)
                (self.native / 'mise').unlink()

    def test_hybrid_preserves_native_node(self):
        self.mise()
        self.tool(self.native, 'cargo', '0.0.1')
        result = self.run_tools('exec', 'all', 'sh', '-c', 'command -v node; node --version; cargo --version')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('node | required=24.20.0 | found=24.20.0 | provider=PATH', result.stderr)
        self.assertIn('cargo | required=1.100.1 | found=1.100.1 | provider=mise', result.stderr)

    def test_mise_without_installed_tool(self):
        self.mise(installed=False)
        (self.native / 'node').unlink()
        result = self.run_tools('check', 'node')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('mise install explicitly', result.stderr)

    def test_shim_effective_version(self):
        self.write(self.native / 'node', f'exec "{self.managed}/node" "$@"\n')
        self.assertEqual(self.run_tools('check', 'node').returncode, 0)
        self.tool(self.managed, 'node', '0.0.1')
        self.assertNotEqual(self.run_tools('check', 'node').returncode, 0)

    def test_failed_version_probe_is_rejected(self):
        self.write(self.native / 'node', 'echo v24.20.0; exit 7\n')
        self.assertNotEqual(self.run_tools('check', 'node').returncode, 0)

    def test_prerelease_is_rejected(self):
        self.tool(self.native, 'rustc', '1.100.1-nightly')
        self.assertNotEqual(self.run_tools('check', 'rust').returncode, 0)

    def test_rustup_proxy_fallback(self):
        self.mise()
        self.tool(self.native, 'cargo', '0.0.1')
        self.write(self.native / 'rustup', f'[ "$1" = which ] && [ "$2" = --toolchain ] && [ "$3" = 1.100.1 ] || exit 1\necho "{self.managed}/$4"\n')
        result = self.run_tools('check', 'rust')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f'path={self.managed}/cargo', result.stderr)

    def test_old_mise_is_rejected(self):
        self.tool(self.native, 'node', '0.0.1')
        self.write(self.native / 'mise', 'echo 2020.1.1\n')
        self.assertNotEqual(self.run_tools('check', 'node').returncode, 0)

    def test_python_minimum(self):
        self.tool(self.native, 'python3', '3.11.0')
        self.assertEqual(self.run_tools('check', 'python').returncode, 0)

    def test_missing_command_has_actionable_error(self):
        result = self.run_tools('exec', 'node', 'missing-project-command')
        self.assertEqual(result.returncode, 127)
        self.assertIn('make setup', result.stderr)
        self.assertEqual(self.run_tools('exec', 'node').returncode, 2)
        self.assertFalse(list(self.root.glob('soundbot-tools.*')))

    def test_exit_status_arguments_environment_and_cleanup(self):
        self.env['SOUNDBOT_TEST_ENV'] = 'preserved'
        result = self.run_tools('exec', 'node', 'sh', '-c', 'echo "$SOUNDBOT_TEST_ENV:$1"; exit 37', '--', 'argument with spaces')
        self.assertEqual(result.returncode, 37)
        self.assertEqual(result.stdout.strip(), 'preserved:argument with spaces')
        self.assertFalse(list(self.root.glob('soundbot-tools.*')))

    def test_term_forwarding(self):
        marker = self.root / 'ready'
        self.write(self.native / 'server', f'trap "exit 42" TERM\necho ready > "{marker}"\nwhile :; do sleep 0.1; done\n')
        process = subprocess.Popen(['/bin/bash', str(self.root / 'scripts/toolchain.sh'), 'exec', 'node', 'server'], env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if marker.exists():
                    break
                time.sleep(0.02)
            self.assertTrue(marker.exists())
            process.send_signal(signal.SIGTERM)
            self.assertEqual(process.wait(timeout=5), 42)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()

    def test_interrupt_forwarding(self):
        marker = self.root / 'ready-int'
        server = self.root / 'server.py'
        server.write_text("import signal, sys, time\nfrom pathlib import Path\nsignal.signal(signal.SIGINT, lambda *_: sys.exit(43))\nPath(sys.argv[1]).touch()\nwhile True: time.sleep(.1)\n")
        process = subprocess.Popen(['/bin/bash', str(self.root / 'scripts/toolchain.sh'), 'exec', 'node', sys.executable, str(server), str(marker)], env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if marker.exists():
                    break
                time.sleep(.02)
            self.assertTrue(marker.exists())
            process.send_signal(signal.SIGINT)
            self.assertEqual(process.wait(timeout=5), 43)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()

    def test_consistency_and_drift(self):
        spec = importlib.util.spec_from_file_location('check_toolchains', ROOT / 'scripts/check-toolchains.py')
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        module.check()
        fixture = self.root / 'repo'
        for name in ['mise.toml', 'package.json', 'package-lock.json', 'apps/server-rust/Cargo.toml', 'apps/server-rust/rust-toolchain.toml', '.github/workflows/ci.yml', '.github/actions/setup-rust/action.yml', '.github/actions/setup-node/action.yml', 'apps/web/Dockerfile', 'apps/server-rust/Dockerfile', 'turbo.json']:
            target = fixture / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / name, target)
        p = fixture / 'apps/server-rust/rust-toolchain.toml'
        p.write_text(p.read_text().replace('1.100.1', '1.100.0'))
        with self.assertRaisesRegex(ValueError, 'rust-toolchain differs'):
            module.check(fixture)
