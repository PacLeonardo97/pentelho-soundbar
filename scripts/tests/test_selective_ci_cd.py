import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def load(name: str):
    mod_name = name.replace("-", "_")
    path = ROOT / "scripts" / f"{name}.py"
    spec = importlib.util.spec_from_file_location(mod_name, path)
    module = importlib.util.module_from_spec(spec)
    assert spec and spec.loader
    sys.modules[mod_name] = module
    spec.loader.exec_module(module)
    return module


classifier = load("classify-changes")
cd_report = load("cd-report")
remote_deploy = load("deploy-production")
verifier = load("verify-image-pair")
promotion = load("promote-image-pair")
retention = load("ghcr-retention")


class SelectiveCIClassificationTests(unittest.TestCase):
    def test_frontend_only_runs_frontend_and_e2e_only(self):
        out = classifier.classify_ci(["apps/web/src/pages/dashboard/index.tsx"])
        self.assertEqual(out["full"], "false")
        self.assertEqual(out["frontend"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["backend"], "false")
        self.assertEqual(out["python"], "false")
        self.assertEqual(out["cpp"], "false")
        self.assertEqual(out["containers"], "false")
        self.assertEqual(out["toolchains"], "false")

    def test_backend_only_runs_backend_e2e_and_python(self):
        out = classifier.classify_ci(["apps/server-rust/src/main.rs"])
        self.assertEqual(out["full"], "false")
        self.assertEqual(out["backend"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["python"], "true")
        self.assertEqual(out["frontend"], "false")
        self.assertEqual(out["cpp"], "false")
        self.assertEqual(out["containers"], "false")
        self.assertEqual(out["toolchains"], "false")

    def test_frontend_dockerfile_or_nginx_enables_containers_and_python(self):
        out = classifier.classify_ci(["apps/web/nginx.activity.conf"])
        self.assertEqual(out["frontend"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["containers"], "true")
        self.assertEqual(out["python"], "true")
        self.assertEqual(out["backend"], "false")

    def test_backend_native_cpp_also_enables_cpp_job(self):
        out = classifier.classify_ci(["apps/server-rust/native/voice/vosk_worker.cpp"])
        self.assertEqual(out["backend"], "true")
        self.assertEqual(out["cpp"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["frontend"], "false")

    def test_both_frontend_and_backend_enables_both_e2e_and_python(self):
        out = classifier.classify_ci(
            ["apps/web/src/app.tsx", "apps/server-rust/src/interfaces/http/overview.rs"]
        )
        self.assertEqual(out["full"], "false")
        self.assertEqual(out["backend"], "true")
        self.assertEqual(out["frontend"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["python"], "true")
        self.assertEqual(out["cpp"], "false")

    def test_docs_only_skips_all_heavy_jobs(self):
        out = classifier.classify_ci(["README.md", "docs/TOOLCHAINS.md", "apps/server-rust/README.md"])
        self.assertEqual(out["full"], "false")
        self.assertEqual(out["reason"], "docs_only")
        for job in classifier.CI_JOBS:
            self.assertEqual(out[job], "false", f"{job} should be skipped for docs-only")

    def test_shared_or_unknown_or_manual_triggers_full_ci(self):
        for files in (
            ["packages/shared/src/index.ts"],
            ["package.json"],
            ["unrecognized-root-file.cfg"],
            None,
        ):
            out = classifier.classify_ci(files)
            self.assertEqual(out["full"], "true", f"expected full CI for {files}")
            for job in classifier.CI_JOBS:
                self.assertEqual(out[job], "true")

        forced = classifier.classify_ci(["README.md"], force_full=True)
        self.assertEqual(forced["full"], "true")
        for job in classifier.CI_JOBS:
            self.assertEqual(forced[job], "true")


class SelectiveCDClassificationTests(unittest.TestCase):
    def test_frontend_only_deploys_only_frontend(self):
        out = classifier.classify_cd(
            backend_files=["apps/web/src/pages/sounds/index.tsx"],
            frontend_files=["apps/web/src/pages/sounds/index.tsx"],
        )
        self.assertEqual(out["deploy_backend"], "false")
        self.assertEqual(out["deploy_frontend"], "true")
        self.assertEqual(out["services_json"], '["frontend"]')

    def test_backend_only_deploys_only_backend(self):
        out = classifier.classify_cd(
            backend_files=["apps/server-rust/src/domain/audio/mod.rs"],
            frontend_files=["apps/server-rust/src/domain/audio/mod.rs"],
        )
        self.assertEqual(out["deploy_backend"], "true")
        self.assertEqual(out["deploy_frontend"], "false")
        self.assertEqual(out["services_json"], '["backend"]')

    def test_both_or_shared_or_unavailable_diff_deploys_both(self):
        for files in (
            ["apps/web/src/app.tsx", "apps/server-rust/src/main.rs"],
            ["packages/shared/src/ws.ts"],
            ["docker-compose.yml"],
            ["unknown-file.xyz"],
            None,
        ):
            out = classifier.classify_cd(backend_files=files, frontend_files=files)
            self.assertEqual(out["deploy_backend"], "true", f"expected backend for {files}")
            self.assertEqual(out["deploy_frontend"], "true", f"expected frontend for {files}")
            self.assertEqual(out["services_json"], '["backend","frontend"]')

    def test_docs_and_ci_only_skips_cd_with_empty_matrix(self):
        out = classifier.classify_cd(
            backend_files=["README.md", ".github/workflows/ci.yml", "apps/web/tests/e2e/sounds.spec.ts"],
            frontend_files=["README.md", ".github/workflows/ci.yml", "apps/web/tests/e2e/sounds.spec.ts"],
        )
        self.assertEqual(out["deploy_backend"], "false")
        self.assertEqual(out["deploy_frontend"], "false")
        self.assertEqual(out["services_json"], "[]")
        self.assertEqual(out["build_matrix"], "[]")

    def test_diverged_production_state_falls_back_to_both_services(self):
        out = classifier.classify_cd(
            backend_files=["README.md"],
            frontend_files=["README.md"],
            diverged=True,
        )
        self.assertEqual(out["deploy_backend"], "true")
        self.assertEqual(out["deploy_frontend"], "true")
        self.assertEqual(out["services_json"], '["backend","frontend"]')
        matrix = json.loads(out["build_matrix"])
        self.assertEqual(len(matrix), 4)
        self.assertEqual(
            {(item["service"], item["arch"]) for item in matrix},
            {("backend", "amd64"), ("backend", "arm64"), ("frontend", "amd64"), ("frontend", "arm64")},
        )

    def test_cumulative_git_diff_from_last_deployed_revision(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            run = lambda *args: subprocess.run(
                ["git", *args], cwd=repo, check=True, capture_output=True, text=True
            )
            run("init", "-b", "main")
            run("config", "user.email", "ci@example.com")
            run("config", "user.name", "CI")
            (repo / "apps/server-rust/src").mkdir(parents=True)
            (repo / "apps/server-rust/src/main.rs").write_text("fn main() {}\n")
            (repo / "README.md").write_text("# Init\n")
            run("add", ".")
            run("commit", "-m", "initial")
            deployed_sha = run("rev-parse", "HEAD").stdout.strip()

            # Commit 1 changes backend; Commit 2 changes only README.md.
            # Diffing from deployed_sha (not HEAD~1) must still detect backend!
            (repo / "apps/server-rust/src/main.rs").write_text("fn main() { println!(\"hi\"); }\n")
            run("add", ".")
            run("commit", "-m", "backend change")
            (repo / "README.md").write_text("# Updated docs\n")
            run("add", ".")
            run("commit", "-m", "docs only")
            head_sha = run("rev-parse", "HEAD").stdout.strip()

            diff_files = subprocess.check_output(
                ["git", "diff", "--name-only", f"{deployed_sha}...{head_sha}"],
                cwd=repo,
                text=True,
            ).splitlines()
            out = classifier.classify_cd(backend_files=diff_files, frontend_files=diff_files)
            self.assertEqual(out["deploy_backend"], "true")
            self.assertEqual(out["deploy_frontend"], "false")

    def test_per_service_base_revisions_avoid_redundant_rebuilds_while_keeping_shared(self):
        # Backend diff since C0 contains historical frontend change (already deployed at C1) + new backend change (C2);
        # Frontend diff since C1 contains only the new backend change (C2).
        out = classifier.classify_cd(
            backend_files=["apps/web/src/already_deployed.tsx", "apps/server-rust/src/main.rs"],
            frontend_files=["apps/server-rust/src/main.rs"],
        )
        self.assertEqual(out["deploy_backend"], "true")
        self.assertEqual(out["deploy_frontend"], "false")
        self.assertEqual(out["services_json"], '["backend"]')

        # Shared change since both deployed revisions triggers both services
        shared_out = classifier.classify_cd(
            backend_files=["apps/web/src/already_deployed.tsx", "packages/shared/src/ws.ts"],
            frontend_files=["packages/shared/src/ws.ts"],
        )
        self.assertEqual(shared_out["deploy_backend"], "true")
        self.assertEqual(shared_out["deploy_frontend"], "true")
        self.assertEqual(shared_out["services_json"], '["backend","frontend"]')


class SelectiveContainerDeployAndReportTests(unittest.TestCase):
    def test_deploy_production_updates_only_changed_container(self):
        old_sha = "a" * 40
        new_sha = "b" * 40
        backend_img = f"ghcr.io/owner/repo-backend@sha256:{'1' * 64}"
        old_web_img = f"ghcr.io/owner/repo-frontend@sha256:{'2' * 64}"
        new_web_img = f"ghcr.io/owner/repo-frontend@sha256:{'3' * 64}"

        old_pair = {
            "teamspeak-soundbot-server": {"image": backend_img, "revision": old_sha},
            "teamspeak-soundbot-web": {"image": old_web_img, "revision": old_sha},
        }
        new_pair = {
            "teamspeak-soundbot-server": {"image": backend_img, "revision": old_sha},
            "teamspeak-soundbot-web": {"image": new_web_img, "revision": new_sha},
        }

        with tempfile.TemporaryDirectory() as td:
            folder = Path(td)
            compose_file = folder / "docker-compose.yml"
            compose_file.write_text("services: {}\n")
            current = {k: dict(v) for k, v in old_pair.items()}
            pulled: list[str] = []
            restarted_services: list[str] = []

            def fake_docker(*args, **_kwargs):
                if args[:2] == ("ps", "-aq"):
                    svc = next(
                        a.split("com.docker.compose.service=")[1]
                        for a in args
                        if "com.docker.compose.service=" in a
                    )
                    return f"cid-{svc}"
                if args[0] == "inspect":
                    svc = args[1].replace("cid-", "")
                    return json.dumps(
                        [
                            {
                                "Config": {
                                    "Image": current[svc]["image"],
                                    "Labels": {
                                        "com.docker.compose.project": "soundbar",
                                        "com.docker.compose.project.working_dir": str(folder),
                                        "com.docker.compose.project.config_files": str(compose_file),
                                        "org.opencontainers.image.revision": current[svc]["revision"],
                                    },
                                },
                                "Image": current[svc]["image"],
                                "State": {"Running": True, "Health": {"Status": "healthy"}},
                            }
                        ]
                    )
                if args[:2] == ("image", "inspect"):
                    img = args[2]
                    rev = new_sha if img == new_web_img else old_sha
                    return json.dumps(
                        [{"Config": {"Labels": {"org.opencontainers.image.revision": rev}, "ExposedPorts": {"81/tcp": {}}}}]
                    )
                if args[0] == "pull":
                    pulled.append(args[1])
                    return ""
                if args[0] == "compose":
                    up_idx = args.index("up")
                    services = [a for a in args[up_idx:] if a in remote_deploy.SERVICES]
                    restarted_services.extend(services)
                    for s in services:
                        current[s] = dict(new_pair[s])
                    return ""
                raise AssertionError(f"Unexpected docker call: {args}")

            with patch.object(remote_deploy, "docker", side_effect=fake_docker):
                report = remote_deploy.transaction(
                    {"new": new_pair, "expected_previous": old_pair, "transaction_id": "tx-1"},
                    phase="apply",
                )

            self.assertEqual(report["result"], "success")
            self.assertEqual(pulled, [new_web_img], "unchanged backend image must not be pulled")
            self.assertEqual(
                restarted_services,
                ["teamspeak-soundbot-web"],
                "unchanged backend container must not be restarted",
            )

    def test_deploy_production_reconciles_drifted_running_container_conservatively(self):
        stale_sha = "0" * 40
        prod_sha = "a" * 40
        new_sha = "b" * 40
        stale_be = f"ghcr.io/owner/repo-backend@sha256:{'0' * 64}"
        prod_be = f"ghcr.io/owner/repo-backend@sha256:{'1' * 64}"
        old_fe = f"ghcr.io/owner/repo-frontend@sha256:{'2' * 64}"
        new_fe = f"ghcr.io/owner/repo-frontend@sha256:{'3' * 64}"

        # Real running Pi state drifted on backend (stale_be instead of prod_be)
        running = {
            "teamspeak-soundbot-server": {"image": stale_be, "revision": stale_sha},
            "teamspeak-soundbot-web": {"image": old_fe, "revision": prod_sha},
        }
        desired = {
            "teamspeak-soundbot-server": {"image": prod_be, "revision": prod_sha},
            "teamspeak-soundbot-web": {"image": new_fe, "revision": new_sha},
        }

        with tempfile.TemporaryDirectory() as td:
            folder = Path(td)
            compose_file = folder / "docker-compose.yml"
            compose_file.write_text("services: {}\n")
            current = {k: dict(v) for k, v in running.items()}
            restarted: list[str] = []

            def fake_docker(*args, **_kwargs):
                if args[:2] == ("ps", "-aq"):
                    svc = next(
                        a.split("com.docker.compose.service=")[1]
                        for a in args
                        if "com.docker.compose.service=" in a
                    )
                    return f"cid-{svc}"
                if args[0] == "inspect":
                    svc = args[1].replace("cid-", "")
                    return json.dumps(
                        [
                            {
                                "Config": {
                                    "Image": current[svc]["image"],
                                    "Labels": {
                                        "com.docker.compose.project": "soundbar",
                                        "com.docker.compose.project.working_dir": str(folder),
                                        "com.docker.compose.project.config_files": str(compose_file),
                                        "org.opencontainers.image.revision": current[svc]["revision"],
                                    },
                                },
                                "Image": current[svc]["image"],
                                "State": {"Running": True, "Health": {"Status": "healthy"}},
                            }
                        ]
                    )
                if args[:2] == ("image", "inspect"):
                    img = args[2]
                    rev = new_sha if img == new_fe else (prod_sha if img == prod_be else stale_sha)
                    return json.dumps(
                        [{"Config": {"Labels": {"org.opencontainers.image.revision": rev}, "ExposedPorts": {"81/tcp": {}}}}]
                    )
                if args[0] == "pull":
                    return ""
                if args[0] == "compose":
                    up_idx = args.index("up")
                    services = [a for a in args[up_idx:] if a in remote_deploy.SERVICES]
                    restarted.extend(services)
                    for s in services:
                        current[s] = dict(desired[s])
                    return ""
                raise AssertionError(f"Unexpected docker call: {args}")

            with patch.object(remote_deploy, "docker", side_effect=fake_docker):
                report = remote_deploy.transaction(
                    {"new": desired, "expected_previous": running, "transaction_id": "tx-drift"},
                    phase="apply",
                )

            self.assertEqual(report["result"], "success")
            self.assertEqual(
                set(restarted),
                {"teamspeak-soundbot-server", "teamspeak-soundbot-web"},
                "drifted backend container must be reconciled alongside frontend",
            )

    def test_cd_report_renders_skipped_when_no_runtime_changes(self):
        needs = {
            "authorize-deploy": {"result": "success"},
            "build": {"result": "skipped"},
            "publish": {"result": "skipped"},
            "deploy": {"result": "skipped"},
            "retention": {"result": "skipped"},
        }
        result, summary = cd_report.render("owner/repo", "a" * 40, "https://example.com", needs, {}, [])
        self.assertEqual(result, "skipped")
        self.assertIn("Final result: **skipped**", summary)

    def test_verify_image_pair_supports_independent_service_shas(self):
        sha_a = "a" * 40
        sha_b = "b" * 40
        idx_a = {
            "annotations": {"org.opencontainers.image.revision": sha_a},
            "manifests": [
                {"platform": {"os": "linux", "architecture": "amd64"}},
                {"platform": {"os": "linux", "architecture": "arm64"}},
            ],
        }
        idx_b = {
            "annotations": {"org.opencontainers.image.revision": sha_b},
            "manifests": [
                {"platform": {"os": "linux", "architecture": "amd64"}},
                {"platform": {"os": "linux", "architecture": "arm64"}},
            ],
        }
        verifier.verify([idx_a, idx_b], [sha_a, sha_b])
        with self.assertRaises(ValueError):
            verifier.verify([idx_a, idx_b], sha_a)


class IndependentRevisionPromotionAndRetentionTests(unittest.TestCase):
    @staticmethod
    def _make_index(sha: str, digest_char: str) -> dict:
        return {
            "digest": "sha256:" + digest_char * 64,
            "annotations": {"org.opencontainers.image.revision": sha},
            "manifests": [
                {"digest": "sha256:" + "e" * 64, "platform": {"os": "linux", "architecture": "amd64"}},
                {"digest": "sha256:" + "f" * 64, "platform": {"os": "linux", "architecture": "arm64"}},
            ],
        }

    def test_independent_sha_promotion_partial_failure_restores_previous_digests(self):
        sha_a = "1" * 40
        sha_old_fe = "2" * 40
        sha_new_fe = "3" * 40
        old_be = self._make_index(sha_a, "a")
        old_fe = self._make_index(sha_old_fe, "b")
        new_fe = self._make_index(sha_new_fe, "c")

        store = {
            f"ghcr.io/owner/repo-backend:{sha_a}": old_be,
            f"ghcr.io/owner/repo-frontend:{sha_old_fe}": old_fe,
            f"ghcr.io/owner/repo-frontend:{sha_new_fe}": new_fe,
            f"ghcr.io/owner/repo-backend@{old_be['digest']}": old_be,
            f"ghcr.io/owner/repo-frontend@{old_fe['digest']}": old_fe,
            f"ghcr.io/owner/repo-frontend@{new_fe['digest']}": new_fe,
            "ghcr.io/owner/repo-backend:latest": old_be,
            "ghcr.io/owner/repo-frontend:latest": old_fe,
        }
        failed_once = {"hit": False}

        def fake_run(cmd, **_kwargs):
            if cmd[:4] == ["docker", "buildx", "imagetools", "inspect"]:
                ref = cmd[5] if cmd[4] == "--raw" else cmd[4]
                if ref not in store:
                    return subprocess.CompletedProcess(cmd, 1, "", "404 Not Found")
                return subprocess.CompletedProcess(cmd, 0, json.dumps(store[ref]), "")
            if cmd[:4] == ["docker", "buildx", "imagetools", "create"]:
                target = cmd[cmd.index("--tag") + 1]
                source = cmd[-1]
                if target == "ghcr.io/owner/repo-frontend:latest" and source.endswith(new_fe["digest"]) and not failed_once["hit"]:
                    failed_once["hit"] = True
                    return subprocess.CompletedProcess(cmd, 1, "", "simulated registry failure")
                store[target] = store[source]
                return subprocess.CompletedProcess(cmd, 0, "", "")
            raise AssertionError(f"Unexpected cmd: {cmd}")

        with self.assertRaisesRegex(promotion.PromotionError, "previous service digests restored"):
            promotion.promote(
                "owner/repo",
                sha_new_fe,
                "latest",
                run=fake_run,
                backend_sha=sha_a,
                frontend_sha=sha_new_fe,
            )

        # Previous independent digests must be restored and recovery-latest preserved
        self.assertEqual(store["ghcr.io/owner/repo-backend:latest"]["digest"], old_be["digest"])
        self.assertEqual(store["ghcr.io/owner/repo-frontend:latest"]["digest"], old_fe["digest"])
        self.assertEqual(store["ghcr.io/owner/repo-backend:recovery-latest"]["digest"], old_be["digest"])
        self.assertEqual(store["ghcr.io/owner/repo-frontend:recovery-latest"]["digest"], old_fe["digest"])

    def test_independent_sha_recovery_from_missing_tag_restores_and_completes(self):
        sha_a = "1" * 40
        sha_old_fe = "2" * 40
        sha_new_fe = "3" * 40
        old_be = self._make_index(sha_a, "a")
        old_fe = self._make_index(sha_old_fe, "b")
        new_fe = self._make_index(sha_new_fe, "c")

        store = {
            f"ghcr.io/owner/repo-backend:{sha_a}": old_be,
            f"ghcr.io/owner/repo-frontend:{sha_new_fe}": new_fe,
            f"ghcr.io/owner/repo-backend@{old_be['digest']}": old_be,
            f"ghcr.io/owner/repo-frontend@{old_fe['digest']}": old_fe,
            f"ghcr.io/owner/repo-frontend@{new_fe['digest']}": new_fe,
            # Interrupted state: backend:latest present, frontend:latest missing, recovery-latest intact
            "ghcr.io/owner/repo-backend:latest": old_be,
            "ghcr.io/owner/repo-backend:recovery-latest": old_be,
            "ghcr.io/owner/repo-frontend:recovery-latest": old_fe,
        }

        def fake_run(cmd, **_kwargs):
            if cmd[:4] == ["docker", "buildx", "imagetools", "inspect"]:
                ref = cmd[5] if cmd[4] == "--raw" else cmd[4]
                if ref not in store:
                    return subprocess.CompletedProcess(cmd, 1, "", "404 Not Found")
                return subprocess.CompletedProcess(cmd, 0, json.dumps(store[ref]), "")
            if cmd[:4] == ["docker", "buildx", "imagetools", "create"]:
                target = cmd[cmd.index("--tag") + 1]
                store[target] = store[cmd[-1]]
                return subprocess.CompletedProcess(cmd, 0, "", "")
            raise AssertionError(f"Unexpected cmd: {cmd}")

        result = promotion.promote(
            "owner/repo",
            sha_new_fe,
            "latest",
            run=fake_run,
            backend_sha=sha_a,
            frontend_sha=sha_new_fe,
        )
        self.assertEqual([r["digest"] for r in result], [old_be["digest"], new_fe["digest"]])
        self.assertEqual(store["ghcr.io/owner/repo-frontend:latest"]["digest"], new_fe["digest"])

    def test_ghcr_retention_validates_independent_latest_and_production_anchors(self):
        import datetime as dt

        now = dt.datetime(2026, 12, 31, 18, 0, tzinfo=dt.timezone.utc)
        old_time = now - dt.timedelta(days=5)
        shas = [f"{i:040x}" for i in range(1, 6)]

        def make_pkg_versions(active_sha: str, prefix: str):
            inv = {}
            for idx, sha in enumerate(shas):
                tags = {sha}
                if sha == active_sha:
                    tags.update({"latest", "production"})
                digest = f"sha256:{prefix}{idx:063x}"
                inv[digest] = retention.Version(
                    id=idx + 1,
                    digest=digest,
                    tags=frozenset(tags),
                    created=old_time + dt.timedelta(hours=idx),
                )
            return inv

        # Backend active on shas[3], frontend active on shas[4] (independent!)
        inv_be = make_pkg_versions(shas[3], "a")
        inv_fe = make_pkg_versions(shas[4], "b")

        class FakeClient:
            def __init__(self):
                self.by_path = {
                    "/be": {v.id: v for v in inv_be.values()},
                    "/fe": {v.id: v for v in inv_fe.values()},
                }
                self.deleted = []
                self.mutate_prod_on_first_read = False

            def api(self, path, method="GET"):
                if method == "DELETE":
                    self.deleted.append(path)
                    return None
                pkg_path, vid_str = path.rsplit("/", 1)
                v = self.by_path[pkg_path][int(vid_str)]
                tags = list(v.tags)
                if self.mutate_prod_on_first_read and "production" in tags:
                    tags.remove("production")
                return {
                    "id": v.id,
                    "name": v.digest,
                    "created_at": v.created.isoformat().replace("+00:00", "Z"),
                    "metadata": {"container": {"tags": tags}},
                }

        class FakePackage:
            def __init__(self, image, path, inv, client):
                self.image = image
                self.path = path
                self._inv = inv
                self.client = client

            def inventory(self):
                return dict(self._inv)

            def graph(self, _inv):
                return {}, {}

        client = FakeClient()
        pkgs = [
            FakePackage("ghcr.io/o/r-backend", "/be", inv_be, client),
            FakePackage("ghcr.io/o/r-frontend", "/fe", inv_fe, client),
        ]
        report = retention.plan_pair(pkgs, [inv_be, inv_fe], now=now, expected_sha=shas[4], apply=True)
        self.assertEqual(report["latestShas"], [shas[3], shas[4]])
        self.assertEqual(report["productionShas"], [shas[3], shas[4]])
        # Each package keeps latest/production + 2 most recent rollbacks = 3 protected, 2 deletable
        self.assertEqual(len(report["packages"][0]["delete"]), 2)
        self.assertEqual(len(report["packages"][1]["delete"]), 2)

        # If production tag disappears mid-execution, execute() must fail closed before deleting
        client.mutate_prod_on_first_read = True
        with self.assertRaisesRegex(retention.SafetyError, "protected reference changed"):
            retention.execute(pkgs, [inv_be, inv_fe], report)
        self.assertEqual(client.deleted, [])

        # Without mutation, execute() deletes only the 4 old non-rollback versions
        client.mutate_prod_on_first_read = False
        retention.execute(pkgs, [inv_be, inv_fe], report)
        self.assertEqual(len(client.deleted), 4)

    def test_transition_from_independent_ab_to_unified_cc_and_rollback(self):
        sha_a = "1" * 40
        sha_b = "2" * 40
        sha_c = "3" * 40
        old_be = self._make_index(sha_a, "a")
        old_fe = self._make_index(sha_b, "b")
        new_be = self._make_index(sha_c, "c")
        new_fe = self._make_index(sha_c, "d")

        def make_store():
            return {
                f"ghcr.io/owner/repo-backend:{sha_c}": new_be,
                f"ghcr.io/owner/repo-frontend:{sha_c}": new_fe,
                f"ghcr.io/owner/repo-backend@{old_be['digest']}": old_be,
                f"ghcr.io/owner/repo-frontend@{old_fe['digest']}": old_fe,
                f"ghcr.io/owner/repo-backend@{new_be['digest']}": new_be,
                f"ghcr.io/owner/repo-frontend@{new_fe['digest']}": new_fe,
                "ghcr.io/owner/repo-backend:latest": old_be,
                "ghcr.io/owner/repo-frontend:latest": old_fe,
            }

        # 1. Clean transition: [A, B] -> [C, C]
        store_ok = make_store()

        def run_ok(cmd, **_kwargs):
            if cmd[:4] == ["docker", "buildx", "imagetools", "inspect"]:
                ref = cmd[5] if cmd[4] == "--raw" else cmd[4]
                if ref not in store_ok:
                    return subprocess.CompletedProcess(cmd, 1, "", "404 Not Found")
                return subprocess.CompletedProcess(cmd, 0, json.dumps(store_ok[ref]), "")
            if cmd[:4] == ["docker", "buildx", "imagetools", "create"]:
                store_ok[cmd[cmd.index("--tag") + 1]] = store_ok[cmd[-1]]
                return subprocess.CompletedProcess(cmd, 0, "", "")
            raise AssertionError(f"Unexpected cmd: {cmd}")

        promoted = promotion.promote("owner/repo", sha_c, "latest", run=run_ok)
        self.assertEqual([r["digest"] for r in promoted], [new_be["digest"], new_fe["digest"]])
        self.assertEqual(store_ok["ghcr.io/owner/repo-backend:recovery-latest"]["digest"], old_be["digest"])
        self.assertEqual(store_ok["ghcr.io/owner/repo-frontend:recovery-latest"]["digest"], old_fe["digest"])

        # 2. Failure mid-promotion: [A, B] -> [C, C] fails on frontend and rolls back to [A, B]
        store_fail = make_store()
        failed_once = {"hit": False}

        def run_fail(cmd, **_kwargs):
            if cmd[:4] == ["docker", "buildx", "imagetools", "inspect"]:
                ref = cmd[5] if cmd[4] == "--raw" else cmd[4]
                if ref not in store_fail:
                    return subprocess.CompletedProcess(cmd, 1, "", "404 Not Found")
                return subprocess.CompletedProcess(cmd, 0, json.dumps(store_fail[ref]), "")
            if cmd[:4] == ["docker", "buildx", "imagetools", "create"]:
                target = cmd[cmd.index("--tag") + 1]
                source = cmd[-1]
                if target == "ghcr.io/owner/repo-frontend:latest" and source.endswith(new_fe["digest"]) and not failed_once["hit"]:
                    failed_once["hit"] = True
                    return subprocess.CompletedProcess(cmd, 1, "", "simulated failure")
                store_fail[target] = store_fail[source]
                return subprocess.CompletedProcess(cmd, 0, "", "")
            raise AssertionError(f"Unexpected cmd: {cmd}")

        with self.assertRaisesRegex(promotion.PromotionError, "previous service digests restored"):
            promotion.promote("owner/repo", sha_c, "latest", run=run_fail)

        self.assertEqual(store_fail["ghcr.io/owner/repo-backend:latest"]["digest"], old_be["digest"])
        self.assertEqual(store_fail["ghcr.io/owner/repo-frontend:latest"]["digest"], old_fe["digest"])


if __name__ == "__main__":
    unittest.main()
