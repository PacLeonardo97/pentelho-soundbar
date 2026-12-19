"""PR20 review regressions: immutable recovery, receipts and workflow boundaries."""
import base64
import copy
import json
import os
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import Mock, patch

from test_cd_resilience import DockerFixture, ROOT, SERVICES, OLD, NEW, load, pair
from test_image_publication import FakeDocker, SHA as PUBLISHED_SHA

remote = load('deploy-production')
transport = load('cd-ssh')
promotion = load('promote-image-pair')


class MissingImages(DockerFixture):
    def __init__(self, folder):
        super().__init__(folder)
        self.missing = set()
        self.fail_download = False

    def __call__(self, *args, **kwargs):
        if args[:2] == ('image', 'inspect') and args[2] in self.missing:
            raise remote.DeployError('docker_operation_failed')
        if args[0] == 'pull' and args[1] in self.missing:
            self.calls.append(args)
            if self.fail_download:
                raise remote.DeployError('docker_operation_failed')
            self.missing.remove(args[1])
            return ''
        try:
            return super().__call__(*args, **kwargs)
        except Exception as error:
            # The reused fixture and loaded remote script own separate module types.
            from test_cd_resilience import remote as fixture_module
            if isinstance(error, fixture_module.DeployError):
                raise remote.DeployError(str(error)) from None
            raise


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.folder = Path(self.temp.name)
        self.docker = MissingImages(self.folder)
        self.config = {'new': self.docker.new, 'expected_previous': self.docker.old, 'transaction_id': 'c' * 32}

    def execute(self, phase='apply'):
        with patch.object(remote, 'docker', side_effect=self.docker):
            return remote.transaction(self.config, phase=phase)

    def test_rollback_downloads_both_evicted_images_by_digest_then_verifies_health(self):
        self.docker.missing = {value['image'] for value in self.docker.old.values()}
        self.docker.failure = 'health'
        result = self.execute()
        pulls = [call[1] for call in self.docker.calls if call[0] == 'pull']
        self.assertTrue(set(value['image'] for value in self.docker.old.values()).issubset(pulls))
        self.assertTrue(all('@sha256:' in value for value in pulls))
        self.assertEqual(result['rollback'], 'success')
        self.assertTrue(result['rollback_executed'])
        self.assertTrue(result['previous_preserved'])
        self.assertEqual(self.docker.current, self.docker.old)

    def test_interrupted_deploy_redownloads_old_pair_before_recovery(self):
        self.docker.current = copy.deepcopy(self.docker.new)
        self.docker.missing = {value['image'] for value in self.docker.old.values()}
        (self.folder / '.cd-deployment-state.json').write_text(json.dumps({'phase': 'applying', 'previous': self.docker.old, 'new': self.docker.new, 'transaction_id': 'c' * 32}))
        result = self.execute('snapshot')
        self.assertTrue(result['recovered_interruption'])
        self.assertTrue(result['rollback_executed'])
        self.assertEqual(result['transaction']['phase'], 'rolled_back')
        self.assertFalse(self.docker.missing)
        self.assertEqual(self.docker.current, self.docker.old)

    def test_unavailable_registry_keeps_pending_journal_and_never_claims_rollback(self):
        self.docker.missing = {value['image'] for value in self.docker.old.values()}
        self.docker.failure = 'health'
        self.docker.fail_download = True
        result = self.execute()
        self.assertEqual(result['result'], 'rollback_failed')
        self.assertFalse(result['rollback_executed'])
        self.assertIsNone(result['previous_preserved'])
        self.assertEqual(json.loads((self.folder / '.cd-deployment-state.json').read_text())['phase'], 'applying')

    def test_first_deploy_accepts_legacy_sha_tags_without_container_oci_labels(self):
        original = self.docker.container
        def legacy(service):
            container = original(service)
            container['Image'] = 'local-id-' + service
            container['Config']['Image'] = container['Config']['Image'].split('@')[0] + ':' + OLD
            del container['Config']['Labels']['org.opencontainers.image.revision']
            return container
        self.docker.container = legacy
        snapshot = self.execute('snapshot')
        self.assertEqual(snapshot['previous'], self.docker.old)
        self.assertFalse(snapshot['deployment_started'])
        self.assertFalse(snapshot['rollback_executed'])

    def test_cached_interruption_recovery_does_not_require_registry_login(self):
        self.docker.current = copy.deepcopy(self.docker.new)
        (self.folder / '.cd-deployment-state.json').write_text(json.dumps({'phase':'applying','previous':self.docker.old,'new':self.docker.new}))
        config={**self.config,'phase':'snapshot','registry':{'user':'fixture','token':'fixture-secret'}}
        import io
        with patch.dict(os.environ,{'CD_CONFIG':json.dumps(config)}),patch.object(remote,'docker',side_effect=self.docker),patch('sys.stdout',new_callable=io.StringIO) as output,patch.object(remote.signal,'signal'):
            self.assertEqual(remote.main(),0)
        result=json.loads(output.getvalue())
        self.assertTrue(result['rollback_executed'])
        self.assertEqual(result['rollback'],'success')
        self.assertFalse(any(call[0] in {'login','pull'} for call in self.docker.calls))
        self.assertNotIn('fixture-secret',output.getvalue())

    def test_reexecution_does_not_report_rollback_or_recreate_healthy_containers(self):
        self.docker.current = copy.deepcopy(self.docker.new)
        self.config['expected_previous'] = self.docker.new
        result = self.execute()
        self.assertEqual(result['result'], 'already_current')
        self.assertFalse(result['deployment_started'])
        self.assertFalse(result['rollback_executed'])
        self.assertEqual(self.docker.up, 0)


class AcknowledgementTests(unittest.TestCase):
    def run_loss(self, confirmation):
        old, new = pair(OLD, ('1', '2')), pair(NEW, ('3', '4'))
        ssh = Mock()
        ssh.execute.side_effect = [{'result':'snapshot', 'previous':old}, RuntimeError('disconnected'), confirmation]
        with patch.object(transport, 'compatible'), patch.object(transport, 'load', return_value=Mock()), patch.object(transport.uuid, 'uuid4', return_value=Mock(hex='c' * 32)), patch.dict(os.environ, {'GHCR_USER':'fixture','GHCR_TOKEN':'fixture-secret'}):
            return transport.deploy(ssh, 'owner/repo', new), ssh

    def test_old_version_preserved_is_not_evidence_that_rollback_ran(self):
        result, ssh = self.run_loss({'result':'snapshot', 'previous':pair(OLD,('1','2'))})
        self.assertEqual(result['result'], 'previous_preserved')
        self.assertFalse(result['rollback_executed'])
        self.assertEqual(result['rollback'], 'not_needed')
        self.assertIsNone(result['deployment_started'])
        for call in ssh.execute.call_args_list:
            self.assertIn('registry',call.args[0])

    def test_matching_transaction_receipt_confirms_actual_rollback(self):
        result, _ = self.run_loss({'result':'snapshot','previous':pair(OLD,('1','2')),'transaction':{'transaction_id':'c'*32,'phase':'rolled_back','rollback_executed':True}})
        self.assertEqual(result['rollback'], 'success')
        self.assertTrue(result['rollback_executed'])

    def test_old_receipt_or_unreachable_host_never_claims_confirmed_recovery(self):
        result,_ = self.run_loss({'result':'snapshot','previous':pair(OLD,('1','2')),'transaction':{'transaction_id':'d'*32,'phase':'rolled_back','rollback_executed':True}})
        self.assertEqual(result['result'],'previous_preserved')
        result,_ = self.run_loss(RuntimeError('unreachable'))
        self.assertEqual(result['result'],'deployment_state_unverified')
        self.assertIsNone(result['previous_preserved'])

    def test_unknown_remote_report_cannot_be_misclassified_as_deploy_not_started(self):
        ssh=object.__new__(transport.Ssh)
        ssh.command=['ssh'];ssh.env={}
        import subprocess
        for body in ({'unexpected':True},[],{'result':'invented'}):
            with patch.object(transport.subprocess,'run',return_value=subprocess.CompletedProcess([],20,json.dumps(body),'')):
                with self.assertRaisesRegex(RuntimeError,'invalid_remote_report'):
                    ssh.execute({'phase':'snapshot','new':pair(NEW,('3','4'))})


class DatabaseDiscoveryTests(unittest.TestCase):
    def contract(self, files):
        transport.source_blob.cache_clear()
        entries=[{'path':path,'sha':str(i),'type':'blob'} for i,path in enumerate(files)]
        blobs={str(i):value for i,value in enumerate(files.values())}
        def api(endpoint):
            if '/git/commits/' in endpoint:
                return {'tree':{'sha':'tree'}}
            if '/git/trees/' in endpoint:
                return {'truncated':False,'tree':entries}
            text=blobs[endpoint.rsplit('/',1)[-1]]
            return {'encoding':'base64','size':len(text),'content':base64.b64encode(text.encode()).decode()}
        with patch.object(transport,'api',side_effect=api):
            return transport.database_contract('owner/repo',NEW)

    def test_initializers_outside_name_patterns_and_external_sql_are_detected(self):
        files={'runtime/launch':'#!/bin/sh\nsqlite3 data.db < bootstrap-data', 'apps/server-rust/src/config/storage.rs':'use rusqlite::Connection; fn initialize() {}', 'bootstrap/prepare.py':'import sqlite3\nconnection.execute("ALTER TABLE account ADD COLUMN flag INT")', 'assets/startup.txt':'CREATE TABLE state (id INTEGER);', 'apps/server-rust/src/domain/jobs.rs':'fn start(){ connection.execute_batch(sql); }'}
        self.assertEqual(set(self.contract(files)),set(files))

    def test_startup_wiring_is_guarded_even_without_sql_or_database_names(self):
        files={'apps/server-rust/src/main.rs':'fn main(){ bootstrap(); }', 'apps/server-rust/src/lib.rs':'mod setup;', 'apps/server-rust/src/app/mod.rs':'fn start(){ prepare(); }', 'apps/server-rust/build.rs':'fn main(){ generate(); }'}
        self.assertEqual(set(self.contract(files)),set(files))

    def test_non_database_source_does_not_block_unrelated_releases(self):
        contract=self.contract({'apps/server-rust/src/domain/math.rs':'fn add(x:i32)->i32{x+1}', 'apps/web/src/form.ts':'const schema = z.string();', 'scripts/tests/test_db.py':'CREATE TABLE fixture(id INT)'} )
        self.assertEqual(contract,{})


class WorkflowBoundaryTests(unittest.TestCase):
    def test_notification_write_permission_is_never_elevated_across_workflow_hops(self):
        cd=(ROOT.parent/'.github/workflows/cd.yml').read_text()
        deploy=(ROOT.parent/'.github/workflows/deploy.yml').read_text()
        def permissions(text):
            match=re.search(r'^permissions:\n((?:  [^\n]+\n)+)',text,re.MULTILINE)
            return dict(re.findall(r'  ([\w-]+): (\w+)',match.group(1)))
        self.assertEqual(permissions(cd)['pull-requests'],'write')
        self.assertEqual(permissions(deploy)['pull-requests'],'write')
        jobs=deploy.split('\njobs:\n',1)[1]
        report=jobs.split('\n  report:\n',1)[1]
        self.assertIn('      pull-requests: write',report)
        for job in ('authorize-deploy','build','publish','deploy'):
            body=re.split(r'\n  [\w-]+:\n', jobs.split('  '+job+':\n',1)[1], maxsplit=1)[0]
            self.assertIn('      pull-requests: read',body)
        self.assertNotIn('packages: write',report.split('    steps:',1)[0])

    def test_real_publication_outputs_flow_through_workflow_mapping_into_deployer(self):
        workflow=(ROOT.parent/'.github/workflows/deploy.yml').read_text()
        for role in ('backend','frontend'):
            self.assertIn(role+': ${{ steps.pair.outputs.'+role+' }}',workflow)
            self.assertIn(role.upper()+'_IMAGE: ${{ needs.publish.outputs.'+role+' }}',workflow)
        registry=FakeDocker()
        real_promote=promotion.promote
        with tempfile.TemporaryDirectory() as directory:
            folder=Path(directory)
            output=folder/'published'
            with patch.dict(os.environ,{'GITHUB_OUTPUT':str(output)}),patch('sys.argv',['promote-image-pair.py','--repository','owner/repo','--sha',PUBLISHED_SHA,'--tag','latest']),patch.object(promotion,'promote',side_effect=lambda *args,**kwargs:real_promote(*args,run=registry,**kwargs)),patch('builtins.print'):
                promotion.main()
            published=dict(line.split('=',1) for line in output.read_text().splitlines())
            fixture=MissingImages(folder)
            fixture.old=pair('b'*40,('c','d'));fixture.new=pair(PUBLISHED_SHA,('a','b'));fixture.current=copy.deepcopy(fixture.old)
            class LocalSsh:
                def __init__(self,_directory): pass
                def prepare(self): pass
                def close(self): pass
                def execute(self,config):
                    def boundary(*args, **kwargs):
                        output=fixture(*args, **kwargs)
                        if args[:2]==('image','inspect') and args[2].startswith('local-id-'):
                            value=json.loads(output);value[0]['Config']['Labels']={}
                            return json.dumps(value)
                        return output
                    with patch.object(remote,'docker',side_effect=boundary):
                        return remote.transaction(config,phase=config['phase'])
            original_container=fixture.container
            def legacy_container(service):
                value=original_container(service)
                if fixture.current[service]['revision']=='b'*40:
                    value['Image']='local-id-'+service
                    value['Config']['Image']=value['Config']['Image'].split('@')[0]+':latest'
                    del value['Config']['Labels']['org.opencontainers.image.revision']
                return value
            fixture.container=legacy_container
            real_inspect, real_protect=promotion.inspect,promotion.protect_pair
            proxy=Mock(verifier=promotion.verifier)
            proxy.inspect.side_effect=lambda reference,*args,**kwargs:real_inspect(reference,registry,**kwargs)
            proxy.protect_pair.side_effect=lambda *args:real_protect(*args,run=registry)
            env={'GITHUB_REPOSITORY':'owner/repo','GITHUB_SHA':PUBLISHED_SHA,'GITHUB_OUTPUT':str(folder/'deployed'),'BACKEND_IMAGE':published['backend'],'FRONTEND_IMAGE':published['frontend'],'PI_HOST':'fixture','GHCR_USER':'fixture','GHCR_TOKEN':'fixture-secret'}
            with patch.dict(os.environ,env),patch.object(transport,'Ssh',LocalSsh),patch.object(transport,'connectivity'),patch.object(transport,'compatible'),patch.object(transport,'load',return_value=proxy):
                self.assertEqual(transport.main(),0,(folder/'deployed').read_text())
            result=json.loads((folder/'deployed').read_text().split('=',1)[1])
            self.assertEqual(result['result'],'success')
            self.assertEqual(fixture.current,fixture.new)
            self.assertEqual(result['new'][SERVICES[0]]['image'],published['backend'])
            self.assertEqual(result['new'][SERVICES[1]]['image'],published['frontend'])


if __name__=='__main__':
    unittest.main()
