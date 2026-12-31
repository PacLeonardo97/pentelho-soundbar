#!/usr/bin/env python3
"""Bounded SSH transport and pre-deploy guards; never print credentials or raw SSH output."""
import base64
import importlib.util
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time
import uuid


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace('-', '_'), Path(__file__).with_name(name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def connectivity(host):
    for delay in (0, 2, 4):
        time.sleep(delay)
        try:
            with socket.create_connection((host, 22), timeout=3):
                return
        except (OSError, TimeoutError):
            pass
    route = subprocess.run(["ip", "route", "get", host], capture_output=True, timeout=5)
    print(f"Connectivity failed: ssh_port_unreachable; route_available={route.returncode == 0}")
    raise RuntimeError("ssh_port_unreachable")


class Ssh:
    def __init__(self, directory):
        self.directory = Path(directory)
        host, user = os.environ["PI_HOST"], os.environ["PI_USER"]
        if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9.:-]*", host) or not re.fullmatch(r"[a-z_][a-z0-9_-]*", user):
            raise RuntimeError("invalid_ssh_target")
        known = os.environ.get("PI_SSH_KNOWN_HOSTS", "")
        if not known.strip():
            raise RuntimeError("pinned_ssh_known_hosts_required")
        for name, value in (("identity", os.environ["PI_SSH_KEY"]), ("known_hosts", known)):
            path = self.directory / name
            path.write_text(value.rstrip() + "\n")
            path.chmod(0o600)
        self.env = dict(os.environ)
        askpass = self.directory / "askpass"
        askpass.write_text('#!/bin/sh\nprintf "%s\\n" "$PI_SSH_PASSPHRASE"\n')
        askpass.chmod(0o700)
        agent = subprocess.check_output(["ssh-agent", "-s"], text=True, timeout=10)
        self.env.update(dict(re.findall(r"(SSH_AUTH_SOCK|SSH_AGENT_PID)=([^;]+);", agent)))
        self.env.update(SSH_ASKPASS=str(askpass), SSH_ASKPASS_REQUIRE="force", DISPLAY=":0")
        self.command = ["ssh", "-T", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=yes", "-o", f"UserKnownHostsFile={self.directory / 'known_hosts'}", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-o", "LogLevel=ERROR", "-i", str(self.directory / "identity"), f"{user}@{host}", "python3", "-"]

    def close(self):
        subprocess.run(["ssh-agent", "-k"], env=self.env, capture_output=True, timeout=10, check=False)

    def prepare(self):
        result = subprocess.run(["ssh-add", str(self.directory / "identity")], env=self.env, stdin=subprocess.DEVNULL, capture_output=True, timeout=15)
        if result.returncode:
            raise RuntimeError("ssh_key_authentication_failed")

    def execute(self, config):
        encoded = base64.b64encode(json.dumps(config).encode()).decode()
        source = Path(__file__).with_name("deploy-production.py").read_text()
        program = f"import os,base64\nos.environ['CD_CONFIG']=base64.b64decode('{encoded}').decode()\n" + source
        result = subprocess.run(self.command, env=self.env, input=program, text=True, capture_output=True, timeout=1800)
        if result.returncode == 255:
            error = result.stderr.lower()
            category = "ssh_authentication_failed" if "permission denied" in error else "ssh_host_key_failed" if "host key" in error else "ssh_timeout_or_disconnected"
            raise RuntimeError(category)
        if len(result.stdout) > 65536:
            raise RuntimeError("invalid_remote_report")
        try:
            report = json.loads(result.stdout)
            allowed = {"snapshot", "success", "already_current", "deploy_not_started", "deploy_failed", "rollback_failed", "preflight_failed", "deployment_state_unverified"}
            if not isinstance(report, dict) or report.get("result") not in allowed:
                raise RuntimeError("invalid_remote_report")
            successful = report.get("result") in {"snapshot", "success", "already_current"}
            if result.returncode not in {0, 20, 30} or successful != (result.returncode == 0):
                raise RuntimeError("remote_exit_status_mismatch")
            return report
        except ValueError:
            raise RuntimeError("invalid_remote_report") from None


def deploy(ssh, repository, new, report=None):
    report = report if report is not None else {"stages": {}}
    def timed(name, operation):
        started = time.monotonic()
        try:
            result = operation()
        except (RuntimeError, OSError, subprocess.SubprocessError, ValueError, KeyError):
            report["stages"][name] = {"result": "failure", "seconds": round(time.monotonic() - started, 3)}
            raise
        report["stages"][name] = {"result": "success", "seconds": round(time.monotonic() - started, 3)}
        return result
    registry = {"user": os.environ["GHCR_USER"], "token": os.environ["GHCR_TOKEN"]}
    transaction_id = uuid.uuid4().hex
    snapshot = timed("capture_production_pair", lambda: ssh.execute({"phase": "snapshot", "new": new, "registry": registry}))
    if snapshot["result"] != "snapshot":
        return snapshot
    previous = snapshot["previous"]
    if any(not value.get("revision") for value in previous.values()):
        promotion = load("promote-image-pair")
        indexes = [promotion.inspect(previous[service]["image"], subprocess.run, require_index=True) for service in ("teamspeak-soundbot-server", "teamspeak-soundbot-web")]
        revisions = [idx.get("annotations", {}).get("org.opencontainers.image.revision", "") for idx in indexes]
        promotion.verifier.verify(indexes, revisions)
        previous = {service: dict(value) for service, value in previous.items()}
        for service, rev in zip(("teamspeak-soundbot-server", "teamspeak-soundbot-web"), revisions):
            if previous[service].get("revision") not in {None, rev}:
                raise RuntimeError("running_revision_metadata_conflict")
            previous[service]["revision"] = rev
    report["previous"] = previous
    report["previous_preserved"] = snapshot.get("previous_preserved", True)
    if previous != new:
        promotion = load("promote-image-pair")
        pair = [promotion.inspect(previous[s]["image"], subprocess.run, require_index=True) for s in ("teamspeak-soundbot-server", "teamspeak-soundbot-web")]
        prev_revisions = [previous[s]["revision"] for s in ("teamspeak-soundbot-server", "teamspeak-soundbot-web")]
        promotion.verifier.verify(pair, prev_revisions)
        protect_kwargs = {"allow_independent": True} if len(set(prev_revisions)) != 1 else {}
        timed("protect_rollback_images", lambda: promotion.protect_pair(repository, pair, "rollback", **protect_kwargs))
    try:
        response = timed("remote_apply", lambda: ssh.execute({"phase": "apply", "new": new, "expected_previous": previous, "transaction_id": transaction_id, "registry": registry}))
        if response["result"] not in {"success", "already_current"}:
            report["stages"]["remote_apply"]["result"] = "failure"
        return {"previous": previous, "new": new, **response}
    except (RuntimeError, OSError, subprocess.SubprocessError):
        # Lost acknowledgement is not proof of either success or rollback.
        try:
            recovered = ssh.execute({"phase": "snapshot", "new": new, "registry": registry})
            if recovered["result"] == "snapshot" and recovered["previous"] == new:
                return {**recovered, "previous": previous, "result": "success", "acknowledgement_recovered": True}
            if recovered["result"] == "snapshot" and recovered["previous"] == previous:
                journal = recovered.get("transaction", {})
                confirmed = recovered.get("recovered_interruption") or (journal.get("transaction_id") == transaction_id and journal.get("phase") == "rolled_back" and journal.get("rollback_executed") is True)
                if confirmed:
                    return {**recovered, "result": "deploy_failed", "rollback": "success", "rollback_executed": True, "previous_preserved": True}
                return {**recovered, "result": "previous_preserved", "rollback": "not_needed", "rollback_executed": False, "previous_preserved": True, "deployment_started": None}
        except (RuntimeError, OSError, subprocess.SubprocessError):
            pass
        return {"result": "deployment_state_unverified", "rollback": "unverified", "rollback_executed": False, "previous_preserved": None, "deployment_started": None, "previous": previous, "new": new, "stages": {}}



def main():
    started = time.monotonic()
    report = {"result": "deploy_not_started", "rollback": "not_needed", "deployment_started": False, "rollback_executed": False, "previous_preserved": None, "stages": {}}
    stage = "connectivity"
    try:
        repository, revision = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]
        if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository) or not re.fullmatch(r"[0-9a-f]{40}", revision):
            raise RuntimeError("invalid_revision")
        new = {}
        for service, variable, rev_var, suffix in (
            ("teamspeak-soundbot-server", "BACKEND_IMAGE", "BACKEND_REVISION", "backend"),
            ("teamspeak-soundbot-web", "FRONTEND_IMAGE", "FRONTEND_REVISION", "frontend"),
        ):
            reference = os.environ[variable]
            service_rev = os.environ.get(rev_var) or revision
            if not re.fullmatch(r"[0-9a-f]{40}", service_rev):
                raise RuntimeError("invalid_revision")
            if not re.fullmatch(re.escape(f"ghcr.io/{repository.lower()}-{suffix}@sha256:") + r"[0-9a-f]{64}", reference):
                raise RuntimeError("immutable_image_pair_required")
            new[service] = {"image": reference, "revision": service_rev}
        report["new"] = new
        at = time.monotonic()
        connectivity(os.environ["PI_HOST"])
        report["stages"]["connectivity"] = {"result": "success", "seconds": round(time.monotonic() - at, 3)}
        stage = "ssh"
        with tempfile.TemporaryDirectory(prefix="soundbar-ssh-") as directory:
            ssh = Ssh(directory)
            try:
                ssh.prepare()
                stage = "deployment"
                remote = deploy(ssh, repository, new, report=report)
                report["stages"].update(remote.pop("stages", {}))
                report.update(remote)
            finally:
                ssh.close()
    except (RuntimeError, OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
        categories = {"ssh_authentication_failed", "ssh_key_authentication_failed", "ssh_host_key_failed", "ssh_timeout_or_disconnected", "ssh_port_unreachable", "pinned_ssh_known_hosts_required"}
        reason = str(error) if isinstance(error, RuntimeError) and str(error) in categories else "operation_failed"
        report["reason"] = reason
        report["stages"][stage] = {"result": "failure"}
        # Raw exception/SSH/Docker output can contain secret values. Never echo it.
        print(f"::error::Deployment failed during {stage}: {reason}")
    report["seconds"] = round(time.monotonic() - started, 3)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
        stream.write("report=" + json.dumps(report) + "\n")
    return 0 if report["result"] in {"success", "already_current"} else 1


if __name__ == "__main__":
    raise SystemExit(main())
