"""Real cache integrity and watcher recovery against isolated repositories."""
import json
import os
import signal
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[4]
SCRIPTS = ROOT / 'packages/code-quality/scripts'


class CacheRecoveryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='soundbot-cache-recovery-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.quality = self.root / 'packages/code-quality'
        shutil.copytree(SCRIPTS / 'shared', self.quality / 'scripts/shared')
        shutil.copytree(SCRIPTS / 'analysis', self.quality / 'scripts/analysis')
        subprocess.run(['git', 'init', '-q', str(self.root)], check=True)
        (self.root / 'apps/web').mkdir(parents=True)
        (self.root / 'apps/web/source.ts').write_text('first')
        (self.quality / '.cache/reports').mkdir(parents=True)

    def node(self, code):
        result = subprocess.run(['node', '--input-type=module', '-e', code], cwd=self.root,
                                capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_valid_missing_corrupt_report_and_cache_recovery(self):
        self.node('''
import assert from 'node:assert/strict';
import {writeFileSync,unlinkSync} from 'node:fs';
import {getFingerprint,saveCache,readCache} from './packages/code-quality/scripts/analysis/analysis-cache.mjs';
const step='coverage:frontend', report='frontend.lcov';
const path='packages/code-quality/.cache/reports/'+report;
const hash=getFingerprint(step);
writeFileSync(path,'valid coverage');
assert.equal(saveCache(step,report,hash),true);
assert.equal(readCache(step,report,hash),true);
writeFileSync(path,'corrupt');
assert.equal(readCache(step,report,hash),false);
unlinkSync(path);
assert.equal(readCache(step,report,hash),false);
writeFileSync(path,'recovered coverage');
assert.equal(saveCache(step,report,hash),true);
assert.equal(readCache(step,report,hash),true);
writeFileSync('packages/code-quality/.cache/fingerprints/coverage-frontend.json','{');
assert.equal(readCache(step,report,hash),false);
''')

    def test_source_changes_during_analysis_invalidate_cache(self):
        self.node('''
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {getFingerprint,saveCache,readCache} from './packages/code-quality/scripts/analysis/analysis-cache.mjs';
const step='coverage:frontend', hash=getFingerprint(step);
writeFileSync('packages/code-quality/.cache/reports/frontend.lcov','valid');
writeFileSync('apps/web/source.ts','changed during analysis');
assert.equal(saveCache(step,'frontend.lcov',hash),false);
assert.equal(readCache(step,'frontend.lcov',getFingerprint(step)),false);
''')

    def test_analyzer_cleans_separate_worker_groups(self):
        commands = ['analyze:cpp', 'coverage:frontend', 'coverage:rust', 'coverage:python']
        (self.quality / 'package.json').write_text(json.dumps({
            'name': 'isolated-analysis-fixture', 'private': True,
            'scripts': {name: 'python3 worker.py' for name in commands},
        }))
        (self.quality / 'worker.py').write_text("""
import json,os,signal,time
from pathlib import Path
marker=Path('.cache')/('worker-'+str(os.getpid())+'.json')
def stop(signum,frame):
    marker.with_suffix('.stopped').write_text(str(signum))
    raise SystemExit(0)
signal.signal(signal.SIGTERM,stop)
marker.write_text(json.dumps({'pid':os.getpid(),'group':os.getpgrp()}))
while True:
    time.sleep(.05)
""")
        workers = []
        with (self.root / 'analysis.log').open('w') as output:
            process = subprocess.Popen(['node', str(self.quality / 'scripts/analysis/analyze.mjs')],
                                       cwd=self.root, stdout=output, stderr=output, start_new_session=True)
            try:
                deadline = time.monotonic() + 15
                markers = []
                while time.monotonic() < deadline:
                    markers = list((self.quality / '.cache').glob('worker-*.json'))
                    if len(markers) == 4:
                        break
                    time.sleep(.05)
                self.assertEqual(len(markers), 4, (self.root / 'analysis.log').read_text())
                workers = [json.loads(marker.read_text()) for marker in markers]
                self.assertEqual(len({worker['group'] for worker in workers}), 4)
                self.assertTrue(all(worker['group'] != process.pid for worker in workers))
                process.terminate()
                self.assertEqual(process.wait(timeout=20), 130)
                for marker in markers:
                    self.assertEqual(marker.with_suffix('.stopped').read_text(), str(signal.SIGTERM))
                for worker in workers:
                    with self.assertRaises(ProcessLookupError):
                        os.killpg(worker['group'], 0)
                self.assertIn('Exclusive analysis lock released.', (self.root / 'analysis.log').read_text())
            finally:
                for group in {process.pid, *(worker['group'] for worker in workers)}:
                    try:
                        os.killpg(group, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                process.wait(timeout=5)

    def test_watcher_debounce_queued_changes_retry_and_shutdown(self):
        watcher = self.quality / 'scripts/analysis/watcher.mjs'
        # Accelerate the fixture's clocks without exposing production settings.
        watcher.write_text(watcher.read_text().replace('30_000', '100').replace('60_000', '150'))
        analyzer = self.quality / 'scripts/analysis/analyze.mjs'
        analyzer.write_text('''
import {appendFileSync,existsSync,writeFileSync} from 'node:fs';
appendFileSync('events','start\\n');
const retry=!existsSync('failed-once');
writeFileSync('failed-once','1');
setTimeout(()=>{appendFileSync('events','end\\n');process.exit(retry?1:0)},300);
process.on('SIGTERM',()=>{appendFileSync('events','stopped\\n');process.exit(130)});
''')
        events = self.quality / 'events'
        # Internal fixture outputs must not be treated as source changes.
        analyzer.write_text(analyzer.read_text().replace("'events'", "'.cache/events'").replace("'failed-once'", "'.cache/failed-once'"))
        events = self.quality / '.cache/events'
        with (self.root / 'watcher.log').open('w') as log:
            process = subprocess.Popen(['node', str(watcher)], cwd=self.root, stdout=log, stderr=log)
            try:
                def wait_for(predicate):
                    deadline = time.monotonic() + 8
                    while time.monotonic() < deadline:
                        if predicate():
                            return
                        time.sleep(.025)
                    self.fail((self.root / 'watcher.log').read_text())
                wait_for(lambda: events.exists())
                for i in range(5):
                    (self.root / 'apps/web/source.ts').write_text(str(i))
                    time.sleep(.01)
                wait_for(lambda: events.read_text().count('end') >= 2)
                time.sleep(.4)
                lines = events.read_text().splitlines()
                self.assertEqual(lines, ['start', 'end', 'start', 'end'])
                (self.root / 'apps/web/source.ts').write_text('shutdown pending debounce')
                process.terminate()
                self.assertEqual(process.wait(timeout=5), 143)
                self.assertEqual(events.read_text().splitlines(), lines)
            finally:
                if process.poll() is None:
                    process.kill()
                process.wait(timeout=5)


if __name__ == '__main__':
    unittest.main()
