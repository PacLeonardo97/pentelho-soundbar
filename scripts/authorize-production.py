"""Authorize production using previously validated source content."""

import io
import json
import os
import re
import subprocess
import zipfile


def api(endpoint):
    return json.loads(
        subprocess.check_output(
            ["gh", "api", endpoint],
            text=True,
        )
    )


def paginated(endpoint, key=None):
    separator = "&" if "?" in endpoint else "?"
    page = 1

    while True:
        response = api(
            f"{endpoint}{separator}per_page=100&page={page}"
        )
        items = response[key] if key else response

        yield from items

        if len(items) < 100:
            return

        page += 1


def read_evidence(repository, artifact_id):
    archive = subprocess.check_output(
        [
            "gh",
            "api",
            f"repos/{repository}/actions/artifacts/{artifact_id}/zip",
        ]
    )

    with zipfile.ZipFile(io.BytesIO(archive)) as bundle:
        info = bundle.getinfo("validated-source.json")

        if info.file_size > 16384:
            raise ValueError("Invalid evidence size")

        return json.loads(bundle.read(info))


def main():
    repository = os.environ["GITHUB_REPOSITORY"]
    sha = os.environ["GITHUB_SHA"]
    prefix = f"repos/{repository}"

    if os.environ["GITHUB_REF"] != "refs/heads/main":
        raise RuntimeError("Production requires main")

    if os.environ["GITHUB_EVENT_NAME"] not in {
        "push", "workflow_dispatch",
    }:
        raise RuntimeError("Unauthorized production event")

    commit = api(f"{prefix}/commits/{sha}")
    tree = commit["commit"]["tree"]["sha"]

    pull_requests = [
        pr
        for pr in paginated(f"{prefix}/commits/{sha}/pulls")
        if pr["base"]["ref"] == "main"
        and pr.get("merge_commit_sha") == sha
        and pr.get("merged_at")
    ]

    if not pull_requests:
        raise RuntimeError("No merged pull request for revision")

    for pr in pull_requests:
        number = pr["number"]
        head = pr["head"]["sha"]

        endpoint = (
            f"{prefix}/actions/workflows/ci.yml/runs"
            f"?event=pull_request&head_sha={head}"
        )

        for run in paginated(endpoint, "workflow_runs"):
            run_id = run["id"]
            attempt = run["run_attempt"]

            jobs = paginated(
                f"{prefix}/actions/runs/{run_id}/attempts/{attempt}/jobs",
                "jobs",
            )

            if not any(
                job["name"] == "Quality Gate"
                and job["conclusion"] == "success"
                for job in jobs
            ):
                continue

            artifacts = paginated(
                f"{prefix}/actions/runs/{run_id}/artifacts",
                "artifacts",
            )

            for artifact in artifacts:
                if artifact["expired"]:
                    continue

                if artifact["name"] != f"validated-source-{attempt}":
                    continue

                evidence = read_evidence(repository, artifact["id"])

                expected = {
                    "tree": tree,
                    "ref": f"refs/pull/{number}/merge",
                    "run_id": run_id,
                    "run_attempt": attempt,
                }

                if not all(
                    evidence.get(key) == value
                    for key, value in expected.items()
                ):
                    continue

                validated_sha = evidence.get("sha", "")

                if not isinstance(validated_sha, str):
                    continue

                if not re.fullmatch(r"[0-9a-f]{40}", validated_sha):
                    continue

                validated_commit = api(
                    f"{prefix}/git/commits/{validated_sha}"
                )

                if validated_commit["tree"]["sha"] != tree:
                    continue

                print(f"Authorized production revision: {sha}")
                print(f"Validated source tree: {tree}")
                print(f"Approved pull request: #{number}")
                print(f"Approved CI run: {run_id}")
                return

    raise RuntimeError(
        "No successful CI execution matches the production source tree"
    )


if __name__ == "__main__":
    main()
