#!/usr/bin/env python3
"""Paired GHCR retention. Read-only unless --apply; never delete blobs or packages."""
from __future__ import annotations

import argparse
import base64
import datetime as dt
import hashlib
import json
import os
import re
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path

SHA = re.compile(r"[0-9a-f]{40}\Z")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}\Z")
INDEX_TYPES = {"application/vnd.oci.image.index.v1+json", "application/vnd.docker.distribution.manifest.list.v2+json"}
MANIFEST_TYPES = {"application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"}
ACCEPT = ", ".join(sorted(INDEX_TYPES | MANIFEST_TYPES))
MAX_VERSIONS = 20_000


class SafetyError(RuntimeError):
    """An incomplete view must never authorize deletion."""


class SafeRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        original, target = urllib.parse.urlsplit(req.full_url), urllib.parse.urlsplit(newurl)
        if target.scheme != "https" or target.netloc != original.netloc:
            raise SafetyError("Refusing a cross-origin/downgrade credential redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


class HttpStatusError(SafetyError):
    def __init__(self, status, host):
        super().__init__(f"HTTP {status} from {host}; verify package permissions and registry availability")
        self.status = status


class HttpClient:
    def __init__(self, token: str, actor: str, *, opener=None, sleep=time.sleep):
        self.token = token
        self.actor = actor
        self.opener = opener or urllib.request.build_opener(SafeRedirect()).open
        self.sleep = sleep
        self.registry_tokens: dict[str, str] = {}

    def request(self, url: str, headers: dict, method="GET"):
        if urllib.parse.urlsplit(url).netloc not in {"api.github.com", "ghcr.io"} or not url.startswith("https://"):
            raise SafetyError("Refusing credentials outside the GitHub API/GHCR HTTPS origins")
        for attempt in range(4):
            try:
                request = urllib.request.Request(url, headers=headers, method=method)
                with self.opener(request, timeout=45) as response:
                    if method == "DELETE" and response.status != 204:
                        raise SafetyError("GitHub did not confirm package-version deletion with HTTP 204")
                    body = response.read(16 * 1024 * 1024 + 1)
                    if len(body) > 16 * 1024 * 1024:
                        raise SafetyError("Registry/API response exceeds the safe metadata limit")
                    return body, dict(response.headers)
            except urllib.error.HTTPError as error:
                error.close()
                limited = error.code == 429 or (error.code == 403 and error.headers.get("X-RateLimit-Remaining") == "0")
                if attempt < 3 and (limited or error.code in {500, 502, 503, 504}):
                    retry = error.headers.get("Retry-After", "")
                    delay = min(int(retry), 60) if retry.isdecimal() else 2 ** (attempt + 1)
                    self.sleep(max(delay, 1))
                    continue
                # Never echo response bodies, request headers, or tokens.
                raise HttpStatusError(error.code, urllib.parse.urlsplit(url).netloc) from None
            except (urllib.error.URLError, TimeoutError, OSError):
                if attempt < 3:
                    self.sleep(2 ** (attempt + 1))
                    continue
                raise SafetyError("Connection/timeout failure querying GitHub/GHCR") from None
        raise SafetyError("HTTP retries exhausted")

    def api(self, path: str, method="GET"):
        headers = {"Authorization": f"Bearer {self.token}", "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"}
        body, _ = self.request("https://api.github.com" + path, headers, method)
        if method == "DELETE":
            return None
        try:
            return json.loads(body)
        except (ValueError, UnicodeError):
            raise SafetyError("Invalid JSON returned by GitHub") from None

    def manifest(self, package: str, digest: str, *, refresh_auth=True):
        if not DIGEST.fullmatch(digest):
            raise SafetyError("Invalid manifest digest in package inventory")
        if package not in self.registry_tokens:
            query = urllib.parse.urlencode({"service": "ghcr.io", "scope": f"repository:{package}:pull"})
            credentials = base64.b64encode(f"{self.actor}:{self.token}".encode()).decode()
            raw, _ = self.request("https://ghcr.io/token?" + query, {"Authorization": "Basic " + credentials})
            try:
                bearer = json.loads(raw)["token"]
                if not isinstance(bearer, str) or not bearer:
                    raise ValueError
            except (ValueError, KeyError, TypeError):
                raise SafetyError("Invalid registry authentication response") from None
            self.registry_tokens[package] = bearer
        try:
            raw, _ = self.request(f"https://ghcr.io/v2/{package}/manifests/{digest}", {"Authorization": "Bearer " + self.registry_tokens[package], "Accept": ACCEPT})
        except HttpStatusError as error:
            if error.status == 401 and refresh_auth:
                del self.registry_tokens[package]
                return self.manifest(package, digest, refresh_auth=False)
            raise
        if "sha256:" + hashlib.sha256(raw).hexdigest() != digest:
            raise SafetyError("Registry manifest digest verification failed")
        try:
            return json.loads(raw)
        except (ValueError, UnicodeError):
            raise SafetyError("Invalid registry manifest JSON") from None


@dataclass(frozen=True)
class Version:
    id: int
    digest: str
    tags: frozenset[str]
    created: dt.datetime


def parse_version(value) -> Version:
    try:
        tags = value["metadata"]["container"]["tags"]
        version = Version(value["id"], value["name"], frozenset(tags), dt.datetime.fromisoformat(value["created_at"].replace("Z", "+00:00")))
        if not isinstance(version.id, int) or not DIGEST.fullmatch(version.digest) or not isinstance(tags, list) or any(not isinstance(t, str) for t in tags) or version.created.tzinfo is None:
            raise ValueError
        return version
    except (KeyError, TypeError, ValueError, AttributeError):
        raise SafetyError("Incomplete/malformed package version metadata") from None


class Package:
    def __init__(self, client, owner: str, name: str, owner_type: str):
        self.client = client
        self.name = name
        self.image = f"{owner}/{name}"
        self.path = f"/{owner_type}/{owner}/packages/container/{urllib.parse.quote(name, safe='')}/versions"

    def inventory(self) -> dict[str, Version]:
        versions: dict[str, Version] = {}
        ids = set()
        for page in range(1, MAX_VERSIONS // 100 + 2):
            entries = self.client.api(f"{self.path}?state=active&per_page=100&page={page}")
            if not isinstance(entries, list):
                raise SafetyError("Package pagination did not return an array")
            for item in entries:
                version = parse_version(item)
                if version.id in ids or version.digest in versions:
                    raise SafetyError("Package inventory changed during pagination; retry later")
                versions[version.digest] = version
                ids.add(version.id)
            if len(versions) > MAX_VERSIONS:
                raise SafetyError("Package inventory exceeds the safety bound")
            if len(entries) < 100:
                return versions
        raise SafetyError("Package pagination exceeded the safety bound")

    def graph(self, versions):
        edges: dict[str, set[str]] = {}
        subjects: dict[str, set[str]] = {}
        pending = list(versions)
        for version in versions.values():
            for tag in version.tags:
                match = re.fullmatch(r"sha256-([0-9a-f]{64})(?:\.(?:sig|att|sbom))?", tag)
                if match:
                    pending.append("sha256:" + match[1])
        while pending:
            digest = pending.pop()
            if digest in edges:
                continue
            if len(edges) >= MAX_VERSIONS * 2:
                raise SafetyError("Manifest graph exceeds the safety bound")
            manifest = self.client.manifest(self.image, digest)
            if not isinstance(manifest, dict) or manifest.get("schemaVersion") != 2:
                raise SafetyError("Unsupported manifest schema; deletion blocked")
            media = manifest.get("mediaType")
            refs = set()
            if media in INDEX_TYPES:
                children = manifest.get("manifests")
                if not isinstance(children, list):
                    raise SafetyError("Incomplete multiarch manifest")
                if any(not isinstance(child, dict) for child in children):
                    raise SafetyError("Malformed multiarch descriptor")
                for child in children:
                    value = child.get("digest", "")
                    if not isinstance(value, str) or not DIGEST.fullmatch(value):
                        raise SafetyError("Malformed multiarch digest")
                    refs.add(value)
                if len(children) and not refs:
                    raise SafetyError("Invalid multiarch descriptors")
            elif media not in MANIFEST_TYPES:
                raise SafetyError("Unknown manifest media type; deletion blocked")
            if "subject" in manifest:
                if not isinstance(manifest["subject"], dict):
                    raise SafetyError("Malformed manifest subject")
                subject = manifest["subject"].get("digest", "")
                if not isinstance(subject, str) or not DIGEST.fullmatch(subject):
                    raise SafetyError("Malformed subject digest")
                refs.add(subject)
                # A kept subject also keeps its attached signatures/attestations.
                subjects.setdefault(subject, set()).add(digest)
            if any(not isinstance(ref, str) or not DIGEST.fullmatch(ref) for ref in refs):
                raise SafetyError("Malformed manifest reference")
            edges[digest] = refs
            pending.extend(refs - edges.keys())
        # Legacy OCI/cosign referrer tags encode a subject outside the JSON
        # manifest. Treat these explicit tags as references, never as garbage.
        for version in versions.values():
            for tag in version.tags:
                match = re.fullmatch(r"sha256-([0-9a-f]{64})(?:\.(?:sig|att|sbom))?", tag)
                if match:
                    subject = "sha256:" + match[1]
                    edges[version.digest].add(subject)
                    subjects.setdefault(subject, set()).add(version.digest)
        return edges, subjects


def aliases(versions, tag: str) -> Version:
    found = [v for v in versions.values() if tag in v.tags]
    if len(found) != 1:
        raise SafetyError(f"Exactly one '{tag}' reference is required in each package")
    return found[0]


def commit_of(version: Version) -> str:
    commits = [tag for tag in version.tags if SHA.fullmatch(tag)]
    if len(commits) != 1:
        raise SafetyError("latest/production must identify exactly one full commit SHA")
    return commits[0]


def closure(seeds, edges, subjects):
    protected = set()
    pending = list(seeds)
    while pending:
        node = pending.pop()
        if node in protected:
            continue
        protected.add(node)
        pending.extend(edges.get(node, set()) | subjects.get(node, set()))
    return protected


def plan_pair(packages, inventories, *, now, orphan_hours=24, expected_sha=None, apply=False):
    latest = [commit_of(aliases(v, "latest")) for v in inventories]
    production = [commit_of(aliases(v, "production")) for v in inventories]
    if any(lat != prod for lat, prod in zip(latest, production)):
        raise SafetyError("Backend/frontend latest or production SHAs differ; no cleanup is safe")
    if expected_sha and expected_sha not in set(latest):
        raise SafetyError("The workflow SHA is no longer latest; stale cleanup refused")
    if apply and not expected_sha:
        raise SafetyError("Apply requires the expected SHA and a successfully deployed matching production pair")
    by_sha = [{tag: v for v in inventory.values() for tag in v.tags if SHA.fullmatch(tag)} for inventory in inventories]
    common = by_sha[0].keys() & by_sha[1].keys()
    if len(set(latest)) == 1:
        common_rollback = sorted(common - {latest[0]}, key=lambda sha: (max(index[sha].created for index in by_sha), sha), reverse=True)[:2]
        per_pkg_keep = [{latest[0], production[0], *common_rollback} for _ in inventories]
        retained_shas = [latest[0], *common_rollback]
    else:
        per_pkg_keep = []
        retained_shas = []
        for idx, index in enumerate(by_sha):
            pkg_rollback = sorted(set(index.keys()) - {latest[idx]}, key=lambda sha: (index[sha].created, sha), reverse=True)[:2]
            per_pkg_keep.append({latest[idx], production[idx], *pkg_rollback})
            retained_shas.extend([latest[idx], *pkg_rollback])
    report = {
        "mode": "apply" if apply else "dry-run",
        "status": "planned",
        "latestSha": latest[0],
        "latestShas": latest,
        "productionSha": production[0],
        "productionShas": production,
        "retainedShas": list(dict.fromkeys(retained_shas)),
        "packages": [],
    }
    for package, inventory, keep in zip(packages, inventories, per_pkg_keep, strict=True):
        edges, subjects = package.graph(inventory)
        seeds = set()
        for version in inventory.values():
            special = any(not SHA.fullmatch(tag) for tag in version.tags)
            young_orphan = not version.tags and (now - version.created).total_seconds() < orphan_hours * 3600
            if special or version.tags & keep or young_orphan:
                seeds.add(version.digest)
        # Any manifest absent from the complete API inventory is not deletable and
        # must continue protecting its references as well.
        seeds.update(edges.keys() - inventory.keys())
        protected = closure(seeds, edges, subjects)
        candidates = set(inventory) - protected
        # Delete parents before children. A cycle is never treated as an orphan.
        order = []
        remaining = set(candidates)
        while remaining:
            referenced = {child for parent in remaining for child in edges.get(parent, set()) if child in remaining}
            roots = sorted(remaining - referenced)
            if not roots:
                break
            order.extend(roots)
            remaining.difference_update(roots)
        report["packages"].append({"image": package.image, "versions": len(inventory), "protected": len(protected & inventory.keys()), "cyclesRetained": len(remaining), "delete": [{"id": inventory[d].id, "digest": d, "tags": sorted(inventory[d].tags)} for d in order]})
    return report


def fingerprint(inventory):
    return {(v.id, v.digest, tuple(sorted(v.tags)), v.created) for v in inventory.values()}


def execute(packages, inventories, report):
    # Read both inventories again before the first destructive operation.
    for package, original in zip(packages, inventories, strict=True):
        if fingerprint(package.inventory()) != fingerprint(original):
            raise SafetyError("Registry changed after planning; no versions deleted")
    expected_latests = report.get("latestShas") or [report["latestSha"]] * len(packages)
    expected_prods = report.get("productionShas") or [report["productionSha"]] * len(packages)
    for package, original, result, expected_latest, expected_prod in zip(
        packages, inventories, report["packages"], expected_latests, expected_prods, strict=True
    ):
        latest_anchor = aliases(original, "latest")
        prod_anchor = aliases(original, "production")
        for candidate in result["delete"]:
            # Catch retagging of either latest or production by writers outside the concurrency group.
            current_latest = parse_version(package.client.api(f"{package.path}/{latest_anchor.id}"))
            if (
                current_latest != latest_anchor
                or "latest" not in current_latest.tags
                or commit_of(current_latest) != expected_latest
            ):
                raise SafetyError("A protected reference changed; stopping cleanup")
            current_prod = (
                current_latest
                if prod_anchor.id == latest_anchor.id
                else parse_version(package.client.api(f"{package.path}/{prod_anchor.id}"))
            )
            if (
                current_prod != prod_anchor
                or "production" not in current_prod.tags
                or commit_of(current_prod) != expected_prod
            ):
                raise SafetyError("A protected reference changed; stopping cleanup")
            current = parse_version(package.client.api(f"{package.path}/{candidate['id']}"))
            if current != original[candidate["digest"]]:
                raise SafetyError("Candidate was retagged/changed; stopping cleanup")
            package.client.api(f"{package.path}/{candidate['id']}", "DELETE")
            candidate["deleted"] = True
    report["status"] = "completed"


def write_report(path, report):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(report, indent=2) + "\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repository", required=True, help="owner/repository; package names derive from it")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--apply", action="store_true")
    mode.add_argument("--dry-run", action="store_true")
    parser.add_argument("--expected-sha")
    parser.add_argument("--orphan-hours", type=int, default=24)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args(argv)
    report = {"status": "blocked", "mode": "apply" if args.apply else "dry-run"}
    lock = None
    exit_code = 1
    try:
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,38}/(?!\.{1,2}$)[A-Za-z0-9_.-]+", args.repository) or args.orphan_hours < 24:
            raise SafetyError("Invalid repository or orphan grace period (minimum 24 hours)")
        if args.expected_sha and not SHA.fullmatch(args.expected_sha):
            raise SafetyError("Expected SHA must be a full 40-character commit ID")
        token = os.environ.get("GHCR_TOKEN") or os.environ.get("GITHUB_TOKEN", "")
        actor = os.environ.get("GITHUB_ACTOR", "")
        if not token or not actor:
            raise SafetyError("GITHUB_TOKEN/GHCR_TOKEN and GITHUB_ACTOR are required")
        import fcntl
        lock_path = Path(tempfile.gettempdir()) / ("soundbot-ghcr-retention-" + hashlib.sha256(args.repository.lower().encode()).hexdigest()[:20] + ".lock")
        lock = os.open(lock_path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SafetyError("Another retention operation is running for this repository") from None
        client = HttpClient(token, actor)
        owner, name = args.repository.lower().split("/")
        account = client.api(f"/users/{owner}")
        if not isinstance(account, dict) or account.get("type") not in {"User", "Organization"}:
            raise SafetyError("Cannot determine package owner type")
        owner_type = "orgs" if account["type"] == "Organization" else "users"
        packages = [Package(client, owner, f"{name}-{service}", owner_type) for service in ("backend", "frontend")]
        inventories = [p.inventory() for p in packages]
        report = plan_pair(packages, inventories, now=dt.datetime.now(dt.timezone.utc), orphan_hours=args.orphan_hours, expected_sha=args.expected_sha, apply=args.apply)
        # Persist the reviewable plan before the first destructive call.
        write_report(args.report, report)
        if args.apply:
            execute(packages, inventories, report)
        else:
            report["status"] = "dry-run"
        write_report(args.report, report)
        print(f"GHCR retention {report['status']}: " + ", ".join(f"{p['image']}={len(p['delete'])} candidates" for p in report["packages"]))
        exit_code = 0
    except (SafetyError, OSError) as error:
        report["status"] = "blocked"
        report["error"] = str(error) if isinstance(error, SafetyError) else "Local I/O/locking failure"
        print("GHCR retention blocked: " + report["error"], file=sys.stderr)
        try:
            write_report(args.report, report)
        except OSError:
            print("Unable to persist the retention report", file=sys.stderr)
    finally:
        if lock is not None:
            os.close(lock)
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
