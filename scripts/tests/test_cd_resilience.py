"""Permanent isolated regression coverage for production CD; no production I/O or logs."""
import copy
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace('-', '_'), ROOT / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


remote = load('deploy-production')
transport = load('cd-ssh')
reporter = load('cd-report')
OLD, NEW = 'a' * 40, 'b' * 40
SERVICES = remote.SERVICES


def pair(revision, digits):
    return {service: {'image': f'ghcr.io/owner/repo-{role}@sha256:{digit * 64}', 'revision': revision}
            for service, role, digit in zip(SERVICES, ('backend', 'frontend'), digits)}


class DockerFixture:
    def __init__(self, folder):
        self.folder = folder
        self.old = pair(OLD, ('1', '2'))
        self.new = pair(NEW, ('3', '4'))
        self.current = copy.deepcopy(self.old)
        self.up = 0
        self.calls = []
        self.failure = None
        self.fail_rollback = False
        (folder / 'compose.yml').write_text('services: {}\n')
        self.data = folder / 'data.sqlite'
        with sqlite3.connect(self.data) as db:
            db.execute("CREATE TABLE writes (value TEXT)")
            db.execute("INSERT INTO writes VALUES ('existing')")

    def container(self, service):
        value = self.current[service]
        return {'Image': 'local-image-id', 'Config': {'Image': value['image'], 'Labels': {
            'com.docker.compose.project': 'pentelho', 'com.docker.compose.project.working_dir': str(self.folder),
            'org.opencontainers.image.revision': value['revision']}},
            'State': {'Running': True, 'Health': {'Status': 'unhealthy' if self.failure == 'health' and self.up == 1 else 'healthy'}}}

    def __call__(self, *args, timeout=10, data=None):
        self.calls.append(args)
        if args[0] == 'ps':
            return next((s for s in SERVICES if f'label=com.docker.compose.service={s}' in args), SERVICES[0])
        if args[0] == 'inspect':
            return json.dumps([self.container(args[1])])
        if args[:2] == ('image', 'inspect'):
            if args[2].startswith('local-id-'):
                value = self.current[args[2].removeprefix('local-id-')]
            else:
                value = next(v for v in [*self.old.values(), *self.new.values()] if v['image'] == args[2])
            return json.dumps([{'Config': {'Labels': {'org.opencontainers.image.revision': value['revision']}}, 'RepoDigests': [value['image']]}])
        if args[0] in ('pull', 'login'):
            if self.failure == 'pull' and args[0] == 'pull':
                raise remote.DeployError('docker_operation_failed')
            return '' 
        if args[0] == 'compose':
            self.up += 1
            override = (self.folder / '.cd-images.json').read_text()
            selected = self.old if self.old[SERVICES[0]]['image'] in override else self.new
            self.current = copy.deepcopy(selected)
            if self.up == 1:
                with sqlite3.connect(self.data) as db:
                    db.execute("INSERT INTO writes VALUES ('new-application-write')")
            if (self.up == 1 and self.failure == 'deploy') or (self.up >= 2 and self.fail_rollback):
                raise remote.DeployError('docker_operation_failed')
            return ''
        raise AssertionError(args)


class RemoteDeployTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.folder = Path(self.temp.name)
        self.docker = DockerFixture(self.folder)
        self.config = {'new': self.docker.new, 'expected_previous': self.docker.old}

    def execute(self, phase='apply'):
        with patch.object(remote, 'docker', side_effect=self.docker):
            return remote.transaction(self.config, phase=phase)

    def test_success_uses_only_paired_digests_and_checks_both_services(self):
        result = self.execute()
        self.assertEqual(result['result'], 'success')
        self.assertEqual(self.docker.current, self.docker.new)
        self.assertEqual(result['previous'], self.docker.old)
        self.assertEqual(result['stages']['health']['result'], 'success')
        state = self.folder / '.cd-deployment-state.json'
        self.assertEqual(state.stat().st_mode & 0o777, 0o600)
        self.assertEqual(json.loads(state.read_text())['phase'], 'healthy')
        self.assertTrue(all('--remove-orphans' not in call and '-v' not in call and 'down' not in call for call in self.docker.calls))
        up = next(call for call in self.docker.calls if call[0] == 'compose')
        self.assertIn('--no-deps', up)
        self.assertEqual(up[-2:], SERVICES)

    def test_deploy_and_health_failures_restore_pair_without_discarding_new_data(self):
        for failure in ('deploy', 'health'):
            with self.subTest(failure=failure):
                self.setUp()
                self.docker.failure = failure
                result = self.execute()
                self.assertEqual(result['result'], 'deploy_failed')
                self.assertEqual(result['rollback'], 'success')
                self.assertEqual(result['stages']['rollback_health']['result'], 'success')
                self.assertEqual(self.docker.current, self.docker.old)
                with sqlite3.connect(self.docker.data) as db:
                    self.assertEqual(db.execute("SELECT value FROM writes ORDER BY rowid").fetchall(), [('existing',), ('new-application-write',)])
                self.assertEqual((self.folder / 'compose.yml').read_text(), 'services: {}\n')

    def test_failed_rollback_is_not_reported_as_success_and_remains_recoverable(self):
        self.docker.failure = 'deploy'
        self.docker.fail_rollback = True
        result = self.execute()
        self.assertEqual(result['result'], 'rollback_failed')
        self.assertEqual(result['rollback'], 'failure')
        self.assertEqual(json.loads((self.folder / '.cd-deployment-state.json').read_text())['phase'], 'applying')
        self.docker.fail_rollback = False
        self.docker.failure = None
        result = self.execute(phase='snapshot')
        self.assertEqual(result['result'], 'snapshot')
        self.assertTrue(result['recovered_interruption'])
        self.assertEqual(self.docker.current, self.docker.old)

    def test_existing_tagged_containers_are_snapshotted_by_actual_repo_digest(self):
        original = self.docker.container
        def tagged(service):
            value = original(service)
            value['Image'] = 'local-id-' + service
            value['Config']['Image'] = value['Config']['Image'].split('@')[0] + ':' + OLD
            return value
        self.docker.container = tagged
        report = self.execute(phase='snapshot')
        self.assertEqual(report['previous'],self.docker.old)
        self.assertEqual(self.docker.up,0)

    def test_failed_transaction_commit_also_rolls_back_the_pair(self):
        real_atomic = remote.atomic
        def atomic(path, value):
            if value.get('phase') == 'healthy':
                raise OSError('simulated state storage failure')
            real_atomic(path, value)
        with patch.object(remote, 'atomic', side_effect=atomic):
            report = self.execute()
        self.assertEqual(report['result'], 'deploy_failed')
        self.assertEqual(report['rollback'], 'success')
        self.assertEqual(self.docker.current, self.docker.old)

    def test_reexecution_of_healthy_current_pair_never_recreates_containers(self):
        self.docker.current = copy.deepcopy(self.docker.new)
        self.config['expected_previous'] = self.docker.new
        result = self.execute()
        self.assertEqual(result['result'], 'already_current')
        self.assertEqual(self.docker.up, 0)

    def test_mismatched_revision_or_changed_snapshot_blocks_before_deploy(self):
        self.docker.current[SERVICES[1]]['revision'] = NEW
        with self.assertRaises(remote.DeployError):
            self.execute()
        self.assertEqual(self.docker.up, 0)
        self.docker.current = copy.deepcopy(self.docker.old)
        self.config['expected_previous'] = self.docker.new
        with self.assertRaisesRegex(remote.DeployError, 'production_changed'):
            self.execute()
        self.assertEqual(self.docker.up, 0)

    def test_interrupted_pending_transaction_recovers_previous_pair_before_new_attempt(self):
        self.docker.current = copy.deepcopy(self.docker.new)
        (self.folder / '.cd-deployment-state.json').write_text(json.dumps({'phase': 'applying', 'previous': self.docker.old, 'new': self.docker.new}))
        result = self.execute()
        self.assertTrue(result['recovered_interruption'])
        self.assertEqual(result['result'], 'success')
        self.assertEqual(self.docker.up, 2)

    def test_user_compose_overrides_are_preserved_and_layered_before_image_override(self):
        custom = self.folder / 'compose.deploy.yml'
        custom.write_text('services: {teamspeak-soundbot-server: {environment: {DATA_PATH: /custom}}}\n')
        original = self.docker.container
        def container(service):
            value = original(service)
            value['Config']['Labels']['com.docker.compose.project.config_files'] = f"{self.folder / 'compose.yml'},{custom}"
            return value
        self.docker.container = container
        before = custom.read_bytes()
        self.execute()
        self.assertEqual(custom.read_bytes(), before)
        call = next(call for call in self.docker.calls if call[0] == 'compose')
        self.assertLess(call.index(str(custom)), call.index(str(self.folder / '.cd-images.json')))

    def test_pull_failure_never_changes_running_containers_or_override(self):
        self.docker.failure = 'pull'
        with self.assertRaises(remote.DeployError):
            self.execute()
        self.assertEqual(self.docker.current, self.docker.old)
        self.assertEqual(self.docker.up, 0)
        self.assertFalse((self.folder / '.cd-images.json').exists())

    def test_real_cli_stdin_protocol_returns_distinct_exit_codes_without_secrets(self):
        source = (ROOT / 'deploy-production.py').read_text()
        for failure, rollback, expected in ((None, False, 0), ('health', False, 20), ('deploy', True, 30)):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as directory:
                program = (
                    "import sys, pathlib, json, os\n"
                    f"sys.path.insert(0, {str(Path(__file__).parent)!r})\n"
                    "from test_cd_resilience import DockerFixture, remote as fixture_remote\n"
                    f"fixture = DockerFixture(pathlib.Path({directory!r}))\n"
                    f"fixture.failure={failure!r}; fixture.fail_rollback={rollback!r}\n"
                    "namespace={'__name__':'fixture'}\n"
                    f"exec({source!r}, namespace)\n"
                    "def boundary(*args, **kwargs):\n"
                    "    try: return fixture(*args, **kwargs)\n"
                    "    except fixture_remote.DeployError as error: raise namespace['DeployError'](str(error))\n"
                    "namespace['docker']=boundary\n"
                    "os.environ['CD_CONFIG']=json.dumps({'phase':'apply','new':fixture.new,'expected_previous':fixture.old,'registry':{'user':'fixture','token':'fixture-secret'}})\n"
                    "raise SystemExit(namespace['main']())\n"
                )
                child = subprocess.run([sys.executable, '-B', '-'], input=program, text=True, capture_output=True, timeout=10)
                self.assertEqual(child.returncode, expected, child.stderr)
                self.assertNotIn('fixture-secret', child.stdout + child.stderr)
                self.assertIn(json.loads(child.stdout)['result'], ('success', 'deploy_failed', 'rollback_failed'))

    def test_remote_cli_sanitizes_credentials_even_when_docker_fails(self):
        with patch.dict(os.environ, {'CD_CONFIG': json.dumps({'phase': 'snapshot', 'new': self.docker.new, 'registry': {'user': 'user', 'token': 'fixture-secret-token'}})}), patch.object(remote, 'docker', side_effect=remote.DeployError('docker_operation_failed')), patch('sys.stdout', new_callable=io.StringIO) as output:
            self.assertNotEqual(remote.main(), 0)
            self.assertNotIn('fixture-secret-token', output.getvalue())
            self.assertEqual(json.loads(output.getvalue())['result'], 'deploy_not_started')


class TransportTests(unittest.TestCase):
    def test_connectivity_retries_are_bounded_and_failure_is_explicit(self):
        with patch.object(transport.socket, 'create_connection', side_effect=TimeoutError), patch.object(transport.time, 'sleep') as sleep, patch.object(transport.subprocess, 'run', return_value=subprocess.CompletedProcess([], 1)), patch('builtins.print'):
            with self.assertRaisesRegex(RuntimeError, 'unreachable'):
                transport.connectivity('127.0.0.1')
            self.assertEqual(sleep.call_count, 3)

    def test_database_migration_change_blocks_before_touching_runtime(self):
        with patch.object(transport, 'database_contract', side_effect=[{'migrations/001.sql': 'old'}, {'migrations/001.sql': 'new'}]):
            with self.assertRaisesRegex(RuntimeError, 'maintenance_required'):
                transport.compatible('owner/repo', OLD, NEW)

    def test_database_contract_rejects_truncated_git_trees(self):
        with patch.object(transport, 'api', side_effect=[{'tree': {'sha': OLD}}, {'truncated': True}]):
            with self.assertRaisesRegex(RuntimeError, 'truncated'):
                transport.database_contract('owner/repo', OLD)

    def test_pinned_host_keys_required_without_starting_ssh_agent(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {'PI_HOST': 'localhost', 'PI_USER': 'pi', 'PI_SSH_KNOWN_HOSTS': ''}), patch.object(transport.subprocess, 'check_output') as start:
            with self.assertRaisesRegex(RuntimeError, 'known_hosts_required'):
                transport.Ssh(directory)
            start.assert_not_called()

    def test_ssh_strict_host_verification_and_authentication_diagnostics(self):
        env = {'PI_HOST':'fixture.example', 'PI_USER':'pi', 'PI_SSH_KNOWN_HOSTS':'fixture.example ssh-ed25519 fixture-public-key', 'PI_SSH_KEY':'fixture-private-key', 'PI_SSH_PASSPHRASE':'fixture-passphrase'}
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ,env), patch.object(transport.subprocess,'check_output',return_value='SSH_AUTH_SOCK=/fixture/socket; SSH_AGENT_PID=123;'):
            ssh = transport.Ssh(directory)
            self.assertIn('StrictHostKeyChecking=yes', ssh.command)
            self.assertIn('BatchMode=yes', ssh.command)
            self.assertEqual((Path(directory)/'identity').stat().st_mode & 0o777,0o600)
            for text,category in [('Permission denied SECRET','ssh_authentication_failed'),('Host key verification failed SECRET','ssh_host_key_failed'),('Connection timed out SECRET','ssh_timeout_or_disconnected')]:
                with patch.object(transport.subprocess,'run',return_value=subprocess.CompletedProcess([],255,'',text)):
                    with self.assertRaisesRegex(RuntimeError,category) as error:
                        ssh.execute({'phase':'snapshot','new':pair(NEW,('3','4'))})
                    self.assertNotIn('SECRET',str(error.exception))

    def test_lost_acknowledgement_verifies_remote_state_instead_of_claiming_success(self):
        old, new = pair(OLD, ('1', '2')), pair(NEW, ('3', '4'))
        from unittest.mock import Mock
        for recovered, expected in ((new, 'success'), (old, 'previous_preserved')):
            ssh = Mock()
            ssh.execute.side_effect = [{'result': 'snapshot', 'previous': old}, RuntimeError('disconnected'), {'result': 'snapshot', 'previous': recovered}]
            promotion = Mock()
            with patch.object(transport, 'compatible'), patch.object(transport, 'load', return_value=promotion), patch.dict(os.environ, {'GHCR_USER': 'fixture', 'GHCR_TOKEN': 'fixture-token'}):
                result = transport.deploy(ssh, 'owner/repo', new)
            self.assertEqual(result['result'], expected)
            self.assertEqual(ssh.execute.call_count, 3)


class ReportingTests(unittest.TestCase):
    def test_failure_summary_contains_rollback_digests_and_step_duration(self):
        needs = {key: {'result': 'success'} for key in ('authorize-deploy', 'build', 'publish', 'retention')}
        needs['deploy'] = {'result': 'failure'}
        report = {'previous': pair(OLD, ('1', '2')), 'new': pair(NEW, ('3', '4')), 'rollback': 'success', 'result': 'deploy_failed', 'seconds': 31}
        jobs = [{'name': 'deploy', 'steps': [{'name': 'SSH', 'conclusion': 'failure', 'started_at': '2026-12-19T00:00:00Z', 'completed_at': '2026-12-19T00:00:03Z'}]}]
        result, text = reporter.render('owner/repo', NEW, 'https://github.com/owner/repo/actions/runs/1', needs, report, jobs)
        self.assertEqual(result, 'failure')
        for value in (OLD, NEW, 'sha256:' + '1' * 64, '3.0', 'rollback: **success**', 'authorize-deploy'):
            self.assertIn(value, text)

    def test_notifications_are_idempotent_per_attempt_and_include_run_link(self):
        comments, writes = [], []
        def api(endpoint, method='GET', body=None):
            if '/commits/' in endpoint:
                return [{'number': 1, 'merged_at': 'now', 'merge_commit_sha': NEW, 'base': {'ref': 'main'}}]
            if method == 'GET':
                return comments
            writes.append(body)
            comments.append({'id': 7, 'body': body['body'], 'user': {'login': 'github-actions[bot]'}})
            return comments[-1]
        with patch.object(reporter, 'api', side_effect=api):
            reporter.notify('owner/repo', NEW, '12', '1', 'success duration=5 rollback=none https://github.com/owner/repo/actions/runs/12')
            reporter.notify('owner/repo', NEW, '12', '1', 'success duration=5 rollback=none https://github.com/owner/repo/actions/runs/12')
        self.assertEqual(len(writes), 1)
        self.assertIn('production-deploy:12:1', writes[0]['body'])

    def test_notification_failure_does_not_mask_original_failure_or_remove_summary(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'summary'
            env = {'GITHUB_REPOSITORY': 'PacLeonardo97/pentelho-soundbar', 'GITHUB_SHA': NEW, 'GITHUB_RUN_ID': '1', 'GITHUB_RUN_ATTEMPT': '1', 'GITHUB_REF': 'refs/heads/main', 'CALLER_WORKFLOW': 'PacLeonardo97/pentelho-soundbar/.github/workflows/cd.yml@refs/heads/main', 'CD_NEEDS': json.dumps({'deploy': {'result': 'failure'}}), 'CD_REPORT': '{}', 'GITHUB_STEP_SUMMARY': str(path)}
            with patch.dict(os.environ, env), patch.object(reporter, 'pages', return_value=iter([])), patch.object(reporter, 'notify', side_effect=RuntimeError('unavailable')), patch('builtins.print'):
                self.assertEqual(reporter.main(), 0)
            text = path.read_text()
            self.assertIn('**failure**', text)
            self.assertIn('failed_without_changing_deploy_result', text)

    def test_notification_failure_also_preserves_success(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/'summary'
            needs={key:{'result':'success'} for key in ('authorize-deploy','build','publish','deploy','retention')}
            env={'GITHUB_REPOSITORY':'PacLeonardo97/pentelho-soundbar','GITHUB_SHA':NEW,'GITHUB_RUN_ID':'1','GITHUB_RUN_ATTEMPT':'1','GITHUB_REF':'refs/heads/main','CALLER_WORKFLOW':'PacLeonardo97/pentelho-soundbar/.github/workflows/cd.yml@refs/heads/main','CD_NEEDS':json.dumps(needs),'CD_REPORT':'{}','GITHUB_STEP_SUMMARY':str(path)}
            with patch.dict(os.environ,env),patch.object(reporter,'pages',return_value=iter([])),patch.object(reporter,'notify',side_effect=RuntimeError('unavailable')),patch('builtins.print'):
                self.assertEqual(reporter.main(),0)
            self.assertIn('Final result: **success**',path.read_text())
            self.assertIn('failed_without_changing_deploy_result',path.read_text())


if __name__ == '__main__':
    unittest.main()
