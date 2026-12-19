#!/usr/bin/env python3
"""Remote, project-scoped deployment transaction. Stdlib only; stdout is a safe report."""
import fcntl
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import time

SERVICES = ("teamspeak-soundbot-server", "teamspeak-soundbot-web")
DIGEST = re.compile(r"ghcr\.io/[a-z0-9_.-]+/[a-z0-9_.-]+@(sha256:[0-9a-f]{64})\Z")
SHA = re.compile(r"[0-9a-f]{40}\Z")


class DeployError(RuntimeError):
    pass


def docker(*args, timeout=10, data=None):
    try:
        result = subprocess.run(["docker", *args], input=data, text=True, capture_output=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired):
        raise DeployError("docker_timeout_or_unavailable") from None
    if result.returncode:
        raise DeployError("docker_operation_failed")
    return result.stdout.strip()


def inspect(container):
    # Raw environment and credentials are never read into the report.
    return json.loads(docker("inspect", container))[0]


def running_pair(project):
    pair = {}
    for service in SERVICES:
        ids = docker("ps", "-aq", "--filter", f"label=com.docker.compose.project={project}", "--filter", f"label=com.docker.compose.service={service}").splitlines()
        if len(ids) != 1:
            raise DeployError("expected_one_container_per_service")
        container = inspect(ids[0])
        image = container["Config"]["Image"]
        name = image.split("@")[0].rsplit(":", 1)[0] if "@" not in image else image.split("@")[0]
        if not DIGEST.fullmatch(image):
            descriptors = json.loads(docker("image", "inspect", container["Image"]))[0].get("RepoDigests", [])
            candidates = [d for d in descriptors if d.startswith(name + "@") and DIGEST.fullmatch(d)]
            if len(set(candidates)) != 1:
                raise DeployError("running_image_digest_unverifiable")
            image = candidates[0]
        revision = container["Config"].get("Labels", {}).get("org.opencontainers.image.revision", "")
        if not SHA.fullmatch(revision):
            raise DeployError("running_image_revision_unverifiable")
        pair[service] = {"image": image, "revision": revision}
    if len({entry["revision"] for entry in pair.values()}) != 1:
        raise DeployError("running_pair_revisions_differ")
    return pair


def discover():
    ids = docker("ps", "-aq", "--filter", f"label=com.docker.compose.service={SERVICES[0]}").splitlines()
    if len(ids) != 1:
        raise DeployError("project_discovery_ambiguous")
    labels = inspect(ids[0])["Config"]["Labels"]
    folder = Path(labels["com.docker.compose.project.working_dir"])
    project = labels["com.docker.compose.project"]
    if not folder.is_absolute() or not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", project):
        raise DeployError("invalid_compose_project")
    configured = labels.get("com.docker.compose.project.config_files", "")
    if configured:
        files = [Path(value) for value in configured.split(",")]
        if any(not path.is_absolute() or path.parent.resolve() != folder.resolve() or not path.is_file() for path in files):
            raise DeployError("compose_configuration_unverifiable")
        files = [path for path in files if path.name != ".cd-images.json"]
    else:
        files = [folder / name for name in ("compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml") if (folder / name).is_file()]
        if len(files) != 1:
            raise DeployError("compose_configuration_ambiguous")
    if not files:
        raise DeployError("compose_configuration_missing")
    return folder, project, files


def atomic(path, value):
    temporary = path.with_suffix(".tmp")
    with temporary.open("w", encoding="utf-8") as stream:
        os.chmod(temporary, 0o600)
        json.dump(value, stream)
        stream.flush()
        os.fsync(stream.fileno())
    temporary.replace(path)
    descriptor = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def validate_pair(pair):
    if not isinstance(pair, dict) or set(pair) != set(SERVICES):
        raise DeployError("invalid_immutable_pair")
    if any(not DIGEST.fullmatch(v["image"]) or not SHA.fullmatch(v["revision"]) for v in pair.values()):
        raise DeployError("invalid_immutable_pair")
    if len({v["revision"] for v in pair.values()}) != 1:
        raise DeployError("pair_revisions_differ")


def transaction(config, *, phase):
    if phase not in {"snapshot", "apply"}:
        raise DeployError("invalid_deployment_phase")
    validate_pair(config["new"])
    started = time.monotonic()
    report = {"result": "preflight_failed", "rollback": "not_needed", "stages": {}, "previous": {}, "new": config["new"]}
    folder, project, compose_files = discover()
    state_path = folder / ".cd-deployment-state.json"
    override = folder / ".cd-images.json"

    def compose(*args, timeout=240):
        files = [argument for path in compose_files for argument in ("-f", str(path))]
        return docker("compose", "--project-name", project, *files, "-f", str(override), *args, timeout=timeout)

    def write_pair(pair):
        validate_pair(pair)
        atomic(override, {"services": {service: {"image": pair[service]["image"]} for service in SERVICES}})


    def health(pair):
        actual = running_pair(project)
        if actual != pair:
            raise DeployError("running_pair_does_not_match_digest")
        for service in SERVICES:
            ids = docker("ps", "-aq", "--filter", f"label=com.docker.compose.project={project}", "--filter", f"label=com.docker.compose.service={service}").splitlines()
            state = inspect(ids[0])["State"]
            if not state.get("Running") or state.get("Health", {}).get("Status") != "healthy":
                raise DeployError("health_check_failed")

    def stage(name, operation):
        at = time.monotonic()
        try:
            value = operation()
        except (DeployError, OSError, ValueError, KeyError, TypeError, IndexError):
            report["stages"][name] = {"result": "failure", "seconds": round(time.monotonic() - at, 3)}
            raise
        report["stages"][name] = {"result": "success", "seconds": round(time.monotonic() - at, 3)}
        return value

    with (folder / ".cd-deploy.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise DeployError("another_deployment_owns_project") from None
        pending = json.loads(state_path.read_text()) if state_path.exists() else None
        if pending and pending["phase"] == "applying":
            # Interrupted SSH/session/runner: restore the persisted pre-deploy pair first.
            old = pending["previous"]
            report["previous"] = old
            try:
                write_pair(old)
                stage("interruption_rollback", lambda: compose("up", "-d", "--no-build", "--no-deps", "--pull", "never", "--wait", "--wait-timeout", "180", *SERVICES))
                stage("interruption_health", lambda: health(old))
            except (DeployError, OSError, ValueError, KeyError, TypeError, IndexError):
                report.update(result="rollback_failed", rollback="failure", seconds=round(time.monotonic() - started, 3))
                return report
            pending["phase"] = "rolled_back"
            atomic(state_path, pending)
            report["recovered_interruption"] = True
        old = stage("snapshot", lambda: running_pair(project))
        report["previous"] = old
        stage("previous_health", lambda: health(old))
        if phase == "snapshot":
            report["result"] = "snapshot"
        else:
            if config["expected_previous"] != old:
                raise DeployError("production_changed_since_snapshot")
            new = config["new"]
            if new == old:
                report["result"] = "already_current"
            else:
                # Pull both before touching either running service or the override.
                stage("pull", lambda: [docker("pull", v["image"], timeout=240) for v in new.values()])
                for service in SERVICES:
                    labels = json.loads(docker("image", "inspect", new[service]["image"]))[0]["Config"].get("Labels", {})
                    if labels.get("org.opencontainers.image.revision") != new[service]["revision"]:
                        raise DeployError("pulled_image_revision_mismatch")
                state = {"phase": "applying", "previous": old, "new": new}
                atomic(state_path, state)
                try:
                    write_pair(new)
                    stage("deploy", lambda: compose("up", "-d", "--no-build", "--no-deps", "--pull", "never", "--wait", "--wait-timeout", "180", *SERVICES))
                    stage("health", lambda: health(new))
                    state["phase"] = "healthy"
                    stage("state_commit", lambda: atomic(state_path, state))
                except (DeployError, OSError, ValueError, KeyError, TypeError, IndexError):
                    report["result"] = "deploy_failed"
                    try:
                        write_pair(old)
                        stage("rollback", lambda: compose("up", "-d", "--no-build", "--no-deps", "--pull", "never", "--wait", "--wait-timeout", "180", *SERVICES))
                        stage("rollback_health", lambda: health(old))
                        report["rollback"] = "success"
                        state["phase"] = "rolled_back"
                        atomic(state_path, state)
                    except (DeployError, OSError, ValueError, KeyError, TypeError, IndexError):
                        report["rollback"] = "failure"
                        report["result"] = "rollback_failed"
                else:
                    report["result"] = "success"
    report["seconds"] = round(time.monotonic() - started, 3)
    return report


def main():
    # Config is supplied through encrypted SSH stdin, never argv or a local log.
    config = json.loads(os.environ.pop("CD_CONFIG"))
    phase = config.pop("phase")
    credentials = config.pop("registry", None)
    import tempfile
    try:
        with tempfile.TemporaryDirectory(prefix="soundbar-docker-") as directory:
            os.environ["DOCKER_CONFIG"] = directory
            if credentials:
                docker("login", "ghcr.io", "--username", credentials["user"], "--password-stdin", data=credentials["token"])
            credentials = None
            def interrupted(signum, _frame):
                for item in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
                    signal.signal(item, signal.SIG_IGN)
                raise DeployError("deployment_interrupted")
            for item in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
                signal.signal(item, interrupted)
            report = transaction(config, phase=phase)
    except (DeployError, OSError, ValueError, KeyError, TypeError, IndexError) as error:
        report = {"reason": str(error) if isinstance(error, DeployError) else "invalid_deployment_state", "result": "preflight_failed", "rollback": "not_needed", "new": config.get("new", {}), "stages": {}}
    print(json.dumps(report))
    return 0 if report["result"] in {"snapshot", "success", "already_current"} else (30 if report["rollback"] == "failure" else 20)


if __name__ == "__main__":
    raise SystemExit(main())
