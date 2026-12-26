"""Tests for Discord Activity NGINX isolation, Docker Compose bindings, and CD port rollout/rollback."""
import copy
import importlib.util
import json
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def load_script(name: str):
    spec = importlib.util.spec_from_file_location(
        name.replace("-", "_"), ROOT / "scripts" / f"{name}.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ActivityIsolationPolicyTests(unittest.TestCase):
    def test_docker_compose_binds_activity_port_exclusively_to_loopback_and_hides_backend(self):
        compose = (ROOT / "docker-compose.yml").read_text()
        server_block, web_block = compose.split("teamspeak-soundbot-web:", 1)

        # Backend must never publish ports directly.
        self.assertNotIn("ports:", server_block)

        # Web must preserve private port 80 mapping and bind port 81 strictly on 127.0.0.1.
        self.assertIn('"${WEB_BIND_ADDRESS:-127.0.0.1}:${WEB_PORT:-8080}:80"', web_block)
        self.assertIn('"127.0.0.1:${ACTIVITY_PORT:-8081}:81"', web_block)
        self.assertNotIn("0.0.0.0:8081", web_block)
        self.assertNotIn(":::8081", web_block)

    def test_nginx_activity_config_enforces_default_deny_and_explicit_allowlist(self):
        raw = (ROOT / "apps/web/nginx-activity.conf").read_text()
        cfg = "\n".join(line for line in raw.splitlines() if not line.lstrip().startswith("#"))
        self.assertIn("listen 81;", cfg)
        self.assertIn("merge_slashes on;", cfg)
        self.assertIn("server_tokens off;", cfg)
        self.assertIn("root /usr/share/nginx/activity;", cfg)
        self.assertRegex(cfg, r"location\s+/\s*\{\s*return\s+404;\s*\}")

        # Must NEVER have generic /api/ or /ws or admin routes.
        self.assertNotRegex(cfg, r"location\s+/api/\s*\{")
        self.assertNotIn("/ws", cfg)
        self.assertNotIn("/docs", cfg)
        self.assertNotIn("/api/host-admin", cfg)
        self.assertNotIn("/api/settings", cfg)
        self.assertNotIn("/api/auth", cfg)

        # Must explicitly allow ONLY the Activity routes with Cookie stripped.
        for endpoint in (
            "/api/activity/config",
            "/api/activity/token",
            "/api/activity/refresh",
            "/api/activity/revoke",
            "/api/activity/session",
            "/api/activity/stream",
        ):
            self.assertIn(f"location = {endpoint}", cfg)
        self.assertGreaterEqual(cfg.count('proxy_set_header Cookie "";'), 6)
        self.assertIn("proxy_buffering off;", cfg)
        self.assertIn("proxy_cache off;", cfg)

    def test_dockerfile_packages_isolated_activity_bundle_and_dual_nginx_configs(self):
        dockerfile = (ROOT / "apps/web/Dockerfile").read_text()
        self.assertIn("COPY apps/web/nginx.conf /etc/nginx/conf.d/default.conf", dockerfile)
        self.assertIn("COPY apps/web/nginx-activity.conf /etc/nginx/conf.d/activity.conf", dockerfile)
        self.assertIn("COPY --from=build /app/apps/web/dist-activity /usr/share/nginx/activity", dockerfile)
        self.assertIn("EXPOSE 80 81", dockerfile)

    def test_cd_deploy_adds_loopback_activity_port_and_rollback_removes_it_for_legacy_image(self):
        remote = load_script("deploy-production")
        services = remote.SERVICES
        old_sha, new_sha = "a" * 40, "b" * 40
        old_pair = {
            s: {"image": f"ghcr.io/owner/repo-{r}@sha256:{d * 64}", "revision": old_sha}
            for s, r, d in zip(services, ("backend", "frontend"), ("1", "2"))
        }
        new_pair = {
            s: {"image": f"ghcr.io/owner/repo-{r}@sha256:{d * 64}", "revision": new_sha}
            for s, r, d in zip(services, ("backend", "frontend"), ("3", "4"))
        }

        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / "docker-compose.yml").write_text("services: {}\n")
            state = {"current": copy.deepcopy(old_pair), "up": 0, "fail_new": False}
            overrides_written = []

            def fake_docker(*args, timeout=10, data=None):
                if args[0] == "ps":
                    return next((s for s in services if f"label=com.docker.compose.service={s}" in args), services[0])
                if args[0] == "inspect":
                    svc = args[1]
                    val = state["current"][svc]
                    return json.dumps([{
                        "Image": "local-id",
                        "Config": {
                            "Image": val["image"],
                            "Labels": {
                                "com.docker.compose.project": "pentelho",
                                "com.docker.compose.project.working_dir": str(folder),
                                "org.opencontainers.image.revision": val["revision"],
                            },
                        },
                        "State": {"Running": True, "Health": {"Status": "healthy"}},
                    }])
                if args[:2] == ("image", "inspect"):
                    ref = args[2]
                    is_new = ref == new_pair[services[1]]["image"]
                    rev = new_sha if ref in {v["image"] for v in new_pair.values()} else old_sha
                    exposed = {"80/tcp": {}, "81/tcp": {}} if is_new else {"80/tcp": {}}
                    return json.dumps([{
                        "Config": {
                            "Labels": {"org.opencontainers.image.revision": rev},
                            "ExposedPorts": exposed,
                        },
                        "RepoDigests": [ref],
                    }])
                if args[0] == "pull":
                    return ""
                if args[0] == "compose":
                    state["up"] += 1
                    override = json.loads((folder / ".cd-images.json").read_text())
                    overrides_written.append(override)
                    if state["fail_new"] and state["up"] == 1:
                        raise remote.DeployError("docker_operation_failed")
                    state["current"] = copy.deepcopy(
                        new_pair if override["services"][services[0]]["image"] == new_pair[services[0]]["image"] else old_pair
                    )
                    return ""
                raise AssertionError(args)

            # 1. Forward deploy to image exposing 81/tcp adds 127.0.0.1:${ACTIVITY_PORT:-8081}:81.
            with patch.object(remote, "docker", side_effect=fake_docker):
                report = remote.transaction({"new": new_pair, "expected_previous": old_pair}, phase="apply")
            self.assertEqual(report["result"], "success")
            self.assertEqual(
                overrides_written[-1]["services"]["teamspeak-soundbot-web"].get("ports"),
                ["127.0.0.1:${ACTIVITY_PORT:-8081}:81"],
            )

            # 2. Failed deploy rolls back to legacy image (only 80/tcp) and removes extra port override.
            state["current"] = copy.deepcopy(old_pair)
            state["up"] = 0
            state["fail_new"] = True
            overrides_written.clear()
            with patch.object(remote, "docker", side_effect=fake_docker):
                report_rb = remote.transaction({"new": new_pair, "expected_previous": old_pair}, phase="apply")
            self.assertEqual(report_rb["rollback"], "success")
            self.assertNotIn("ports", overrides_written[-1]["services"]["teamspeak-soundbot-web"])


if __name__ == "__main__":
    unittest.main()
