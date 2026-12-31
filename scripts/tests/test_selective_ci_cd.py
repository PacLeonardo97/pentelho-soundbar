import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def load(name: str):
    path = ROOT / "scripts" / f"{name}.py"
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), path)
    module = importlib.util.module_from_spec(spec)
    assert spec and spec.loader
    spec.loader.exec_module(module)
    return module


classifier = load("classify-changes")
cd_report = load("cd-report")
remote_deploy = load("deploy-production")
verifier = load("verify-image-pair")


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

    def test_backend_only_runs_backend_and_e2e_only(self):
        out = classifier.classify_ci(["apps/server-rust/src/main.rs"])
        self.assertEqual(out["full"], "false")
        self.assertEqual(out["backend"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["frontend"], "false")
        self.assertEqual(out["python"], "false")
        self.assertEqual(out["cpp"], "false")
        self.assertEqual(out["containers"], "false")
        self.assertEqual(out["toolchains"], "false")

    def test_backend_native_cpp_also_enables_cpp_job(self):
        out = classifier.classify_ci(["apps/server-rust/native/voice/vosk_worker.cpp"])
        self.assertEqual(out["backend"], "true")
        self.assertEqual(out["cpp"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["frontend"], "false")

    def test_both_frontend_and_backend_enables_both_and_e2e(self):
        out = classifier.classify_ci(
            ["apps/web/src/app.tsx", "apps/server-rust/src/interfaces/http/overview.rs"]
        )
        self.assertEqual(out["full"], "false")
        self.assertEqual(out["backend"], "true")
        self.assertEqual(out["frontend"], "true")
        self.assertEqual(out["e2e"], "true")
        self.assertEqual(out["python"], "false")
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

    def test_docs_and_ci_only_skips_cd(self):
        out = classifier.classify_cd(
            backend_files=["README.md", ".github/workflows/ci.yml", "apps/web/tests/e2e/sounds.spec.ts"],
            frontend_files=["README.md", ".github/workflows/ci.yml", "apps/web/tests/e2e/sounds.spec.ts"],
        )
        self.assertEqual(out["deploy_backend"], "false")
        self.assertEqual(out["deploy_frontend"], "false")
        self.assertEqual(out["services_json"], "[]")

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


if __name__ == "__main__":
    unittest.main()
