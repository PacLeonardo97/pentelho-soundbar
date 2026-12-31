from pathlib import Path
import re
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]


class ContainerPolicyTests(unittest.TestCase):
    def test_release_retains_unwinding_and_speed_optimization(self):
        profile = tomllib.loads((ROOT / "apps/server-rust/Cargo.toml").read_text())["profile"]["release"]
        self.assertNotEqual(profile.get("panic", "unwind"), "abort")
        self.assertEqual(profile.get("opt-level", 3), 3)
        self.assertIn(profile["lto"], [True, "thin", "fat"])
        self.assertEqual(profile["strip"], "debuginfo", "Retain function symbols for crash diagnosis")

    def test_runtime_keeps_native_voice_and_full_media_capabilities(self):
        source = (ROOT / "apps/server-rust/Dockerfile").read_text()
        runtime = source.split("AS runtime", 1)[1]
        for package in ["ffmpeg", "python3", "curl", "espeak-ng", "gosu", "libatomic1", "libgomp1"]:
            self.assertRegex(runtime, rf"\b{package}\b")
        self.assertNotRegex(runtime, r"apt-get[^\n]*install[^\n]*(?:gcc|build-essential|cmake|rustc)")
        self.assertIn("GGML_NATIVE=OFF", source)
        self.assertIn("armv8.2-a+dotprod+fp16", source)
        self.assertNotIn("--disable-decoder", source)
        self.assertNotIn("pip install", source)

    def test_commit_metadata_does_not_invalidate_dependency_install_layers(self):
        runtime = (ROOT / "apps/server-rust/Dockerfile").read_text().split("AS runtime", 1)[1]
        self.assertGreater(runtime.index("ARG BUILD_GIT_SHA"), runtime.index("apt-get install"))
        self.assertGreater(runtime.index("ARG BUILD_GIT_SHA"), runtime.index("COPY --from=builder"))

    def test_native_export_has_no_sdk_and_preserves_licenses(self):
        script = (ROOT / "scripts/prepare-native-voice-runtime.sh").read_text()
        self.assertNotIn('cp -a "$prefix" "$runtime"', script)
        self.assertIn('test ! -e "$runtime/include"', script)
        self.assertIn("--strip-unneeded", script)
        self.assertIn("ThirdPartyNotices.txt", script)
        setup = (ROOT / "scripts/setup-native-voice.sh").read_text()
        self.assertIn("json-LICENSE.MIT", setup)
        self.assertNotIn('cp "$native_root/downloads/json.hpp" "$native_prefix/share/licenses', setup)

    def test_workflow_publishes_pair_before_deploy_and_retains_after_health_gate(self):
        workflow = (ROOT / ".github/workflows/deploy.yml").read_text()
        self.assertIn("include: ${{ fromJSON(needs.authorize-deploy.outputs.build_matrix) }}", workflow)
        self.assertIn("scripts/classify-changes.py --mode cd", workflow)
        classifier_src = (ROOT / "scripts/classify-changes.py").read_text()
        self.assertIn('"amd64"', classifier_src)
        self.assertIn('"arm64"', classifier_src)
        self.assertIn('"backend": "apps/server-rust/Dockerfile"', classifier_src)
        self.assertIn('"frontend": "apps/web/Dockerfile"', classifier_src)
        self.assertIn("group: deploy-raspberry-pi", workflow)
        self.assertIn("cancel-in-progress: false", workflow)
        self.assertIn("needs: [authorize-deploy, publish, deploy]", workflow)
        self.assertIn("needs.deploy.result == 'success'", workflow)
        self.assertLess(workflow.index("scripts/cd-ssh.py"), workflow.index("--tag production"))
        self.assertIn("compression-level=9,force-compression=true", workflow)
        self.assertIn("--tag latest", workflow)
        retention = (
            ROOT / ".github/workflows/ghcr-retention.yml"
        ).read_text()
        self.assertIn("--expected-sha", retention)
        self.assertIn("--dry-run", retention)
        self.assertIn("ghcr-retention.yml", workflow)

    def test_ci_requires_container_policy_in_quality_gate(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        gate = workflow.split("  quality-gate:", 1)[1]
        self.assertIn("- containers", gate)
        self.assertIn("CONTAINERS_RESULT", gate)

    def test_maintenance_is_separate_from_deployment(self):
        workflows = ROOT / ".github/workflows"
        deploy = (workflows / "deploy.yml").read_text()
        maintenance = (
            workflows / "maintenance-ghcr.yml"
        ).read_text()
        retention = (
            workflows / "ghcr-retention.yml"
        ).read_text()

        self.assertNotIn("  workflow_dispatch:", deploy)
        self.assertNotIn("inputs.retention_only", deploy)
        self.assertNotIn("inputs.retention_dry_run", deploy)

        self.assertIn("  workflow_dispatch:", maintenance)
        self.assertIn("default: true", maintenance)
        self.assertIn("group: deploy-raspberry-pi", maintenance)
        self.assertIn("group: deploy-raspberry-pi", deploy)
        self.assertIn("cancel-in-progress: false", maintenance)

        self.assertIn("  workflow_call:", retention)
        self.assertNotIn("  workflow_dispatch:", retention)
        self.assertNotIn("concurrency:", retention)
        self.assertIn("Unauthorized retention caller", retention)
        self.assertIn("--expected-sha", retention)
        self.assertIn("--dry-run", retention)

        self.assertIn("ghcr-retention.yml", maintenance)
        self.assertIn("ghcr-retention.yml", deploy)
        self.assertNotIn("deploy.yml", maintenance)
        self.assertNotIn("docker/build-push-action", maintenance)
        self.assertNotIn("appleboy/ssh-action", maintenance)

    def test_ci_cd_are_independent(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        cd = (ROOT / ".github/workflows/cd.yml").read_text()
        deploy = (ROOT / ".github/workflows/deploy.yml").read_text()

        self.assertNotIn("  push:", ci)
        self.assertNotIn("deploy-production:", ci)
        self.assertNotIn("deploy.yml", ci)
        self.assertIn("pull_request:", ci)
        self.assertIn("name: Quality Gate", ci)
        self.assertIn("validated-source-", ci)

        self.assertIn("  push:", cd)
        self.assertIn("- main", cd)
        self.assertNotIn("pull_request:", cd)
        self.assertIn("deploy.yml", cd)
        self.assertNotIn("ci.yml", cd)

        self.assertIn("scripts/authorize-production.py", deploy)
        self.assertNotIn("test_ghcr_retention.py", deploy)
        self.assertNotIn("workflows/ci.yml@refs/heads/main", deploy)

    def test_frontend_uses_runtime_base_without_node_dependencies(self):
        dockerfile = (ROOT / "apps/web/Dockerfile").read_text()
        runtime = dockerfile.split("AS runtime", 1)[1]
        self.assertIn("alpine-slim", dockerfile)
        self.assertNotIn("node_modules", runtime)
        self.assertNotIn("npm ", runtime)
        self.assertIn("/app/apps/web/dist", runtime)

    def test_voice_upload_limit_covers_base64_without_changing_video_limit(self):
        config = (ROOT / "apps/web/nginx.conf").read_text()
        voice = re.search(
            r"location\s+(?:\^~\s+)?/api/voice-triggers/\s*\{([^}]+)\}",
            config,
            re.DOTALL,
        )
        self.assertIsNotNone(voice)
        self.assertIn("client_max_body_size 14m", voice.group(1))
        video = re.search(
            r"location\s+=\s+/api/videos/upload\s*\{([^}]+)\}",
            config,
            re.DOTALL,
        )
        self.assertIsNotNone(video)
        self.assertIn("client_max_body_size 2049m", video.group(1))
        self.assertRegex(config, r"location\s+\^~\s+/api/\s*\{")

    def test_nginx_proxies_voice_triggers_without_trailing_slash_redirect(self):
        config = (ROOT / "apps/web/nginx.conf").read_text()
        self.assertIn("absolute_redirect off;", config)
        self.assertIn("port_in_redirect off;", config)
        exact_voice = re.search(r"location = /api/voice-triggers\s*\{([^}]+)\}", config)
        self.assertIsNotNone(
            exact_voice,
            "Exact location = /api/voice-triggers must exist to prevent nginx 301 redirects to port 80",
        )
        self.assertIn("proxy_pass http://teamspeak-soundbot-server:3030;", exact_voice.group(1))
        self.assertIn("proxy_set_header Host $http_host;", exact_voice.group(1))
        self.assertIn("client_max_body_size 14m", exact_voice.group(1))


if __name__ == "__main__":
    unittest.main()
