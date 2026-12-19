import contextlib
import datetime as dt
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import urllib.error

SPEC = importlib.util.spec_from_file_location("ghcr_retention", Path(__file__).parents[1] / "ghcr-retention.py")
retention = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = retention
SPEC.loader.exec_module(retention)
NOW = dt.datetime(2026, 12, 13, tzinfo=dt.timezone.utc)
OLD = NOW - dt.timedelta(days=3)
OCI = "application/vnd.oci.image.manifest.v1+json"
INDEX = "application/vnd.oci.image.index.v1+json"


def manifest(seed, *, children=None, subject=None):
    value = {"schemaVersion": 2, "mediaType": INDEX if children is not None else OCI, "annotations": {"fixture": seed}}
    if children is not None:
        value["manifests"] = [{"digest": d} for d in children]
    else:
        value.update(config={"digest": "sha256:" + "0" * 64}, layers=[])
    if subject:
        value["subject"] = {"digest": subject}
    raw = json.dumps(value, separators=(",", ":")).encode()
    return "sha256:" + hashlib.sha256(raw).hexdigest(), value, raw


def raw_version(version):
    return {"id": version.id, "name": version.digest, "created_at": version.created.isoformat(), "metadata": {"container": {"tags": sorted(version.tags)}}}


class FakeClient:
    def __init__(self):
        self.versions = {}
        self.manifests = {}
        self.deleted = []
        self.calls = []
        self.before_get = None
        self.fail_delete = False

    def api(self, path, method="GET"):
        self.calls.append((path, method))
        if self.before_get:
            self.before_get(path, method)
        if path.startswith("/users/") and "/packages/" not in path:
            return {"type": "User"}
        prefix = path.split("?")[0]
        if "/versions/" in prefix:
            base, raw_id = prefix.rsplit("/", 1)
            selected = next(v for v in self.versions[base].values() if v.id == int(raw_id))
            if method == "DELETE":
                if self.fail_delete:
                    raise retention.SafetyError("HTTP 403; package admin permission required")
                self.deleted.append((base, selected.digest))
                del self.versions[base][selected.digest]
                return None
            return raw_version(selected)
        page = int(path.split("page=")[-1])
        items = list(self.versions[prefix].values())
        return [raw_version(v) for v in items[(page - 1) * 100:page * 100]]

    def manifest(self, image, digest):
        return self.manifests[(image, digest)]


class RetentionTests(unittest.TestCase):
    def setUp(self):
        self.client = FakeClient()
        self.packages = [retention.Package(self.client, "owner", f"repo-{service}", "users") for service in ("backend", "frontend")]
        self.commits = [f"{i:040x}" for i in range(1, 7)]
        self.roots = []
        self.children = []
        for package in self.packages:
            versions = {}
            roots, children = [], []
            for i, sha in enumerate(self.commits):
                child, body, _ = manifest(package.name + sha)
                self.client.manifests[(package.image, child)] = body
                versions[child] = retention.Version(i * 10 + 1, child, frozenset(), OLD)
                root, body, _ = manifest(package.name + sha + "index", children=[child])
                self.client.manifests[(package.image, root)] = body
                tags = {sha}
                if i == 5:
                    tags.update({"latest", "production"})
                versions[root] = retention.Version(i * 10 + 2, root, frozenset(tags), OLD + dt.timedelta(hours=i))
                roots.append(root)
                children.append(child)
            self.client.versions[package.path] = versions
            self.roots.append(roots)
            self.children.append(children)

    def inventories(self):
        return [p.inventory() for p in self.packages]

    def plan(self, **kwargs):
        return retention.plan_pair(self.packages, self.inventories(), now=NOW, **kwargs)

    def test_keeps_exactly_three_identical_commit_pairs_and_all_their_children(self):
        report = self.plan()
        self.assertEqual(report["retainedShas"], list(reversed(self.commits[3:])))
        self.assertEqual(self.client.deleted, [])
        for result, roots, children in zip(report["packages"], self.roots, self.children):
            deleted = [v["digest"] for v in result["delete"]]
            for i in range(3):
                self.assertLess(deleted.index(roots[i]), deleted.index(children[i]))
            for digest in roots[3:] + children[3:]:
                self.assertNotIn(digest, deleted)

    def test_preserves_release_aliases_and_their_multiarch_children(self):
        for package, roots in zip(self.packages, self.roots):
            current = self.client.versions[package.path][roots[0]]
            self.client.versions[package.path][roots[0]] = retention.Version(current.id, current.digest, current.tags | {"v1.0.0", "release/stable"}, current.created)
        report = self.plan()
        for result, roots, children in zip(report["packages"], self.roots, self.children):
            deletes = {v["digest"] for v in result["delete"]}
            self.assertNotIn(roots[0], deletes)
            self.assertNotIn(children[0], deletes)

    def test_subject_attestations_of_retained_versions_are_preserved(self):
        for package, children in zip(self.packages, self.children):
            digest, body, _ = manifest(package.name + "attestation", subject=children[5])
            self.client.manifests[(package.image, digest)] = body
            self.client.versions[package.path][digest] = retention.Version(900, digest, frozenset(), OLD)
        report = self.plan()
        self.assertTrue(all(all(v["id"] != 900 for v in p["delete"]) for p in report["packages"]))

    def test_mismatched_latest_or_production_pair_blocks_every_delete(self):
        package = self.packages[0]
        versions = self.client.versions[package.path]
        old, latest = versions[self.roots[0][0]], versions[self.roots[0][5]]
        versions[old.digest] = retention.Version(old.id, old.digest, old.tags | {"latest"}, old.created)
        versions[latest.digest] = retention.Version(latest.id, latest.digest, latest.tags - {"latest"}, latest.created)
        with self.assertRaisesRegex(retention.SafetyError, "SHAs differ"):
            self.plan()
        self.assertEqual(self.client.deleted, [])

    def test_apply_requires_deployed_latest_and_exact_workflow_sha(self):
        for kwargs in [{"apply": True}, {"apply": True, "expected_sha": self.commits[0]}]:
            with self.assertRaises(retention.SafetyError):
                self.plan(**kwargs)
        self.assertEqual(self.client.deleted, [])

    def test_recent_orphans_and_their_references_are_never_pruned(self):
        for package, roots in zip(self.packages, self.roots):
            digest, body, _ = manifest(package.name + "pending", children=[roots[0]])
            self.client.manifests[(package.image, digest)] = body
            self.client.versions[package.path][digest] = retention.Version(900, digest, frozenset(), NOW)
        report = self.plan()
        for result, roots in zip(report["packages"], self.roots):
            self.assertNotIn(roots[0], {v["digest"] for v in result["delete"]})
            self.assertNotIn(900, {v["id"] for v in result["delete"]})

    def test_pagination_retrieves_all_versions(self):
        package = self.packages[0]
        for i in range(230):
            digest, body, _ = manifest(f"page-{i}")
            self.client.manifests[(package.image, digest)] = body
            self.client.versions[package.path][digest] = retention.Version(1000 + i, digest, frozenset(), OLD)
        self.assertEqual(len(package.inventory()), 242)
        self.assertTrue(any("page=3" in path for path, _ in self.client.calls))

    def test_unknown_or_invalid_manifests_block_plan_before_deletion(self):
        self.client.manifests[(self.packages[0].image, self.roots[0][0])] = {"schemaVersion": 2, "mediaType": "unknown"}
        with self.assertRaises(retention.SafetyError):
            self.plan()
        self.assertEqual(self.client.deleted, [])

    def test_inventory_race_is_detected_before_first_delete(self):
        inventories = self.inventories()
        report = retention.plan_pair(self.packages, inventories, now=NOW, apply=True, expected_sha=self.commits[-1])
        package = self.packages[1]
        version = self.client.versions[package.path][self.roots[1][0]]
        self.client.versions[package.path][version.digest] = retention.Version(version.id, version.digest, version.tags | {"production-backup"}, version.created)
        with self.assertRaisesRegex(retention.SafetyError, "Registry changed"):
            retention.execute(self.packages, inventories, report)
        self.assertEqual(self.client.deleted, [])

    def test_cd_recovery_anchors_protect_previous_pair_and_its_multiarch_children(self):
        for tag in ("rollback", "recovery-latest", "recovery-production"):
            with self.subTest(tag=tag):
                self.setUp()
                for i, package in enumerate(self.packages):
                    version = self.client.versions[package.path][self.roots[i][0]]
                    self.client.versions[package.path][version.digest] = retention.Version(version.id, version.digest, version.tags | {tag}, version.created)
                report = self.plan()
                for i, result in enumerate(report["packages"]):
                    deleted = {value["digest"] for value in result["delete"]}
                    self.assertNotIn(self.roots[i][0], deleted)
                    self.assertNotIn(self.children[i][0], deleted)

    def test_apply_deletes_only_planned_versions_in_parent_first_order(self):
        inventories = self.inventories()
        report = retention.plan_pair(self.packages, inventories, now=NOW, apply=True, expected_sha=self.commits[-1])
        retention.execute(self.packages, inventories, report)
        self.assertEqual(report["status"], "completed")
        self.assertEqual(len(self.client.deleted), 12)
        self.assertTrue(all(v.get("deleted") for p in report["packages"] for v in p["delete"]))
        self.assertTrue(all(len(p.inventory()) == 6 for p in self.packages))

    def test_delete_permission_error_stops_instead_of_claiming_success(self):
        inventories = self.inventories()
        report = retention.plan_pair(self.packages, inventories, now=NOW, apply=True, expected_sha=self.commits[-1])
        self.client.fail_delete = True
        with self.assertRaisesRegex(retention.SafetyError, "403"):
            retention.execute(self.packages, inventories, report)
        self.assertFalse(any(v.get("deleted") for p in report["packages"] for v in p["delete"]))

    def test_cli_defaults_to_dry_run_and_never_logs_token(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(retention, "HttpClient", return_value=self.client), patch.dict(os.environ, {"GITHUB_TOKEN": "SECRET-NEVER-ECHO", "GITHUB_ACTOR": "test"}), contextlib.redirect_stdout(io.StringIO()) as output:
            report = Path(temp) / "report.json"
            self.assertEqual(retention.main(["--repository", "owner/repo", "--report", str(report)]), 0)
            text = report.read_text()
            self.assertEqual(json.loads(text)["status"], "dry-run")
            self.assertNotIn("SECRET-NEVER-ECHO", text + output.getvalue())
            self.assertEqual(self.client.deleted, [])

    def test_invalid_cli_configuration_writes_blocked_report(self):
        with tempfile.TemporaryDirectory() as temp, contextlib.redirect_stderr(io.StringIO()):
            report = Path(temp) / "report.json"
            code = retention.main(["--repository", "../unsafe", "--orphan-hours", "0", "--report", str(report)])
            self.assertEqual(code, 1)
            self.assertEqual(json.loads(report.read_text())["status"], "blocked")

    def test_missing_production_marker_blocks_cleanup(self):
        for package, roots in zip(self.packages, self.roots):
            value = self.client.versions[package.path][roots[-1]]
            self.client.versions[package.path][value.digest] = retention.Version(value.id, value.digest, value.tags - {"production"}, value.created)
        with self.assertRaisesRegex(retention.SafetyError, "production"):
            self.plan()
        self.assertFalse(self.client.deleted)

    def test_malformed_children_or_subjects_fail_closed(self):
        for bad in [
            {"schemaVersion": 2, "mediaType": INDEX, "manifests": [{"digest": {}}]},
            {"schemaVersion": 2, "mediaType": INDEX, "manifests": [None]},
            {"schemaVersion": 2, "mediaType": OCI, "subject": []},
        ]:
            self.client.manifests[(self.packages[0].image, self.roots[0][0])] = bad
            with self.assertRaises(retention.SafetyError):
                self.plan()
        self.assertFalse(self.client.deleted)

    def test_legacy_signature_tag_keeps_its_subject_and_signature(self):
        for package, roots in zip(self.packages, self.roots):
            digest, body, _ = manifest(package.name + "signature")
            self.client.manifests[(package.image, digest)] = body
            tag = "sha256-" + roots[0].split(":")[1] + ".sig"
            self.client.versions[package.path][digest] = retention.Version(900, digest, frozenset({tag}), OLD)
        report = self.plan()
        for result, roots, children in zip(report["packages"], self.roots, self.children):
            deleted = {v["digest"] for v in result["delete"]}
            self.assertNotIn(roots[0], deleted)
            self.assertNotIn(children[0], deleted)
            self.assertFalse(any(v["id"] == 900 for v in result["delete"]))

    def test_unwritable_plan_prevents_any_deletion(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(retention, "HttpClient", return_value=self.client), patch.dict(os.environ, {"GITHUB_TOKEN": "fake", "GITHUB_ACTOR": "test"}), patch.object(retention, "write_report", side_effect=OSError("unwritable")), contextlib.redirect_stderr(io.StringIO()):
            code = retention.main(["--repository", "owner/repo", "--apply", "--expected-sha", self.commits[-1], "--report", str(Path(temp)/"report.json")])
            self.assertEqual(code, 1)
            self.assertFalse(self.client.deleted)

    def test_nonblocking_local_lock_rejects_concurrent_cleanup(self):
        import fcntl
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {"GITHUB_TOKEN": "fake", "GITHUB_ACTOR": "test"}), patch.object(fcntl, "flock", side_effect=BlockingIOError), contextlib.redirect_stderr(io.StringIO()):
            report = Path(temp)/"report.json"
            self.assertEqual(retention.main(["--repository", "owner/repo", "--report", str(report)]), 1)
            self.assertIn("Another retention", json.loads(report.read_text())["error"])
            self.assertFalse(self.client.deleted)

    def test_partial_delete_failure_is_audited_and_protected_versions_survive(self):
        def fail_after_first_delete(path, method):
            if self.client.deleted:
                self.client.fail_delete = True
        self.client.before_get = fail_after_first_delete
        with tempfile.TemporaryDirectory() as temp, patch.object(retention, "HttpClient", return_value=self.client), patch.dict(os.environ, {"GITHUB_TOKEN": "fake", "GITHUB_ACTOR": "test"}), contextlib.redirect_stderr(io.StringIO()):
            report_path = Path(temp)/"report.json"
            code = retention.main(["--repository", "owner/repo", "--apply", "--expected-sha", self.commits[-1], "--report", str(report_path)])
            report = json.loads(report_path.read_text())
            self.assertEqual(code, 1)
            self.assertEqual(report["status"], "blocked")
            self.assertEqual(sum(bool(v.get("deleted")) for p in report["packages"] for v in p["delete"]), 1)
            self.assertEqual(len(self.client.deleted), 1)
            for package, roots in zip(self.packages, self.roots):
                self.assertTrue(all(digest in self.client.versions[package.path] for digest in roots[3:]))

    def test_shared_platform_manifest_kept_by_latest_is_never_deleted(self):
        package = self.packages[0]
        old_root = self.roots[0][-1]
        previous = self.client.versions[package.path].pop(old_root)
        digest, body, _ = manifest("shared-platform-index", children=[self.children[0][0], self.children[0][-1]])
        self.client.manifests[(package.image, digest)] = body
        self.client.versions[package.path][digest] = retention.Version(999, digest, previous.tags, previous.created)
        report = self.plan()
        deleted = {v["digest"] for v in report["packages"][0]["delete"]}
        self.assertNotIn(self.children[0][0], deleted)
        self.assertIn(self.roots[0][0], deleted)


class HttpTests(unittest.TestCase):
    def test_retries_429_and_5xx_with_bounded_backoff(self):
        attempts, delays = [], []
        def opener(request, timeout):
            attempts.append(request)
            if len(attempts) <= 2:
                raise urllib.error.HTTPError(request.full_url, 429 if len(attempts) == 1 else 503, "failure", {"Retry-After": "300"}, None)
            response = io.BytesIO(b"{}")
            response.headers = {}
            return response
        client = retention.HttpClient("fake-token", "test", opener=opener, sleep=delays.append)
        self.assertEqual(client.api("/users/test"), {})
        self.assertEqual(delays, [60, 60])
        self.assertEqual(len(attempts), 3)

    def test_auth_failures_do_not_echo_response_or_retry(self):
        attempts = []
        def opener(request, timeout):
            attempts.append(request)
            raise urllib.error.HTTPError(request.full_url, 403, "SECRET-IN-BODY", {}, None)
        client = retention.HttpClient("SECRET-TOKEN", "test", opener=opener)
        with self.assertRaises(retention.SafetyError) as error:
            client.api("/users/test")
        self.assertNotIn("SECRET", str(error.exception))
        self.assertEqual(len(attempts), 1)

    def test_credential_origin_guard(self):
        client = retention.HttpClient("fake-token", "test")
        for url in ["https://evil.example/", "http://api.github.com/", "https://api.github.com@evil.example/"]:
            with self.assertRaises(retention.SafetyError):
                client.request(url, {})

    def test_manifest_digest_integrity(self):
        responses = [b'{"token":"registry-token"}', b'{}']
        def opener(request, timeout):
            response = io.BytesIO(responses.pop(0))
            response.headers = {}
            return response
        client = retention.HttpClient("fake-token", "test", opener=opener)
        with self.assertRaisesRegex(retention.SafetyError, "digest"):
            client.manifest("owner/image", "sha256:" + "0" * 64)
    def test_expired_registry_bearer_refreshes_once(self):
        digest, manifest_body, raw = manifest("refresh")
        calls = []
        token_count = 0
        def opener(request, timeout):
            nonlocal token_count
            calls.append(request)
            if "/token?" in request.full_url:
                token_count += 1
                payload = json.dumps({"token": f"token-{token_count}"}).encode()
            elif token_count == 1:
                raise urllib.error.HTTPError(request.full_url, 401, "expired", {}, None)
            else:
                payload = raw
            response = io.BytesIO(payload)
            response.headers = {}
            return response
        client = retention.HttpClient("fake", "test", opener=opener)
        self.assertEqual(client.manifest("owner/image", digest), manifest_body)
        self.assertEqual(token_count, 2)

    def test_delete_requires_confirmed_204_response(self):
        def opener(request, timeout):
            response = io.BytesIO(b"{}")
            response.headers = {}
            response.status = 200
            return response
        client = retention.HttpClient("fake", "test", opener=opener)
        with self.assertRaisesRegex(retention.SafetyError, "HTTP 204"):
            client.api("/users/test/packages/container/image/versions/1", "DELETE")


class SimulatedHttpIntegrationTests(unittest.TestCase):
    def test_real_http_transport_pagination_auth_manifests_dry_run_and_apply(self):
        import http.server
        import threading
        import urllib.request
        import urllib.parse
        fixture = RetentionTests()
        fixture.setUp()
        backend = fixture.client
        calls = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_args):
                pass

            def do_GET(self):
                calls.append((self.command, self.path, self.headers.get("Authorization")))
                if self.path.startswith("/token?"):
                    result = {"token": "fake-registry-token"}
                elif self.path.startswith("/v2/"):
                    image, digest = self.path.removeprefix("/v2/").split("/manifests/")
                    result = backend.manifests[(image, digest)]
                else:
                    result = backend.api(self.path)
                payload = json.dumps(result, separators=(",", ":")).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(payload)

            def do_DELETE(self):
                calls.append((self.command, self.path, self.headers.get("Authorization")))
                backend.api(self.path, "DELETE")
                self.send_response(204)
                self.end_headers()

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            def opener(request, timeout):
                url = urllib.parse.urlsplit(request.full_url)
                local = f"http://127.0.0.1:{server.server_port}{url.path}"
                if url.query:
                    local += "?" + url.query
                return urllib.request.urlopen(urllib.request.Request(local, method=request.method, headers=dict(request.headers)), timeout=timeout)
            client = retention.HttpClient("fake-github-token", "test", opener=opener)
            packages = [retention.Package(client, "owner", "repo-" + name, "users") for name in ("backend", "frontend")]
            inventories = [p.inventory() for p in packages]
            report = retention.plan_pair(packages, inventories, now=NOW, apply=False)
            self.assertEqual(backend.deleted, [])
            self.assertEqual(len([c for c in calls if c[1].startswith("/token?")]), 2)
            self.assertTrue(all(c[2] == "Bearer fake-registry-token" for c in calls if c[1].startswith("/v2/")))
            report["mode"] = "apply"
            retention.execute(packages, inventories, report)
            self.assertEqual(report["status"], "completed")
            self.assertEqual(len(backend.deleted), 12)
            self.assertEqual(len([c for c in calls if c[0] == "DELETE"]), 12)
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)

    def test_redirect_handler_never_forwards_credentials_cross_origin(self):
        import urllib.request
        handler = retention.SafeRedirect()
        request = urllib.request.Request("https://api.github.com/users/test", headers={"Authorization": "Bearer FAKE"})
        for location in ["https://evil.example/", "http://api.github.com/users/test", "https://ghcr.io/token"]:
            with self.assertRaises(retention.SafetyError):
                handler.redirect_request(request, None, 302, "redirect", {}, location)


if __name__ == "__main__":
    unittest.main()
