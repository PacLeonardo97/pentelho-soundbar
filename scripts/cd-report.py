#!/usr/bin/env python3
"""Always render the CD summary; upsert one native GitHub PR notification per attempt."""
import datetime as dt
import json
import os
import re
import subprocess


def api(endpoint, *, method="GET", body=None):
    command = ["gh", "api", endpoint, "--method", method]
    if body is not None:
        command += ["--input", "-"]
    return json.loads(subprocess.check_output(command, input=json.dumps(body).encode() if body is not None else None, stderr=subprocess.DEVNULL, timeout=10))


def pages(endpoint, key=None):
    for page in range(1, 6):
        values = api(endpoint + ("&" if "?" in endpoint else "?") + f"per_page=100&page={page}")
        values = values[key] if key else values
        yield from values
        if len(values) < 100:
            return
    raise RuntimeError("pagination_bound")


def seconds(start, end):
    if not start or not end:
        return "—"
    return str(max(0, round((dt.datetime.fromisoformat(end.replace('Z', '+00:00')) - dt.datetime.fromisoformat(start.replace('Z', '+00:00'))).total_seconds(), 1)))


def safe(value):
    # Only public digests, revision IDs, workflow stage names and finite result data.
    return str(value).replace("|", "/").replace("\n", " ").replace("<", "&lt;").replace(">", "&gt;")[:500]


def render(repository, sha, url, needs, report, jobs):
    all_skipped = needs.get("authorize-deploy", {}).get("result") == "success" and all(
        needs.get(key, {}).get("result") == "skipped"
        for key in ("build", "publish", "deploy", "retention")
    )
    success = all(needs.get(key, {}).get("result") == "success" for key in ("authorize-deploy", "build", "publish", "deploy", "retention"))
    result = "skipped" if all_skipped else ("success" if success else "failure")
    lines = ["# Production deployment", f"Revision: `{sha}`", f"[Execution]({url})", f"Final result: **{result}**; rollback: **{safe(report.get('rollback', 'not_needed'))}**", "", "| Stage | Result | Seconds |", "| --- | --- | ---: |"]
    for name, job in needs.items():
        lines.append(f"| {safe(name)} | {safe(job.get('result', 'unknown'))} | — |")
    for job in jobs:
        for step in job.get("steps", []):
            lines.append(f"| {safe(job['name'])}: {safe(step['name'])} | {safe(step.get('conclusion') or step.get('status'))} | {seconds(step.get('started_at'), step.get('completed_at'))} |")
    for name, stage in report.get("stages", {}).items():
        lines.append(f"| remote: {safe(name)} | {safe(stage.get('result'))} | {safe(stage.get('seconds', '—'))} |")
    lines += ["", "| Service | Previous revision / digest | New revision / digest |", "| --- | --- | --- |"]
    for service in ("teamspeak-soundbot-server", "teamspeak-soundbot-web"):
        cells = []
        for key in ("previous", "new"):
            entry = report.get(key, {}).get(service, {})
            cells.append(f"{safe(entry.get('revision', 'unavailable'))} / `{safe(entry.get('image', 'unavailable'))}`")
        lines.append(f"| {service} | {' | '.join(cells)} |")
    lines += ["", f"Deployment started: {safe(report.get('deployment_started', 'unavailable'))}; rollback executed: {safe(report.get('rollback_executed', 'unavailable'))}; previous version preserved: {safe(report.get('previous_preserved', 'unavailable'))}."]
    lines += ["", f"Remote result: {safe(report.get('result', 'not_started'))}; duration: {safe(report.get('seconds', 'unavailable'))} s."]
    return result, "\n".join(lines) + "\n"


def notify(repository, sha, run_id, attempt, message):
    prs = list(pages(f"repos/{repository}/commits/{sha}/pulls"))
    approved = [pr for pr in prs if pr.get("merged_at") and pr.get("merge_commit_sha") == sha and pr["base"]["ref"] == "main"]
    if not approved:
        return "no_merged_pull_request"
    number = approved[0]["number"]
    marker = f"<!-- production-deploy:{run_id}:{attempt} -->"
    body = marker + "\n" + message
    endpoint = f"repos/{repository}/issues/{number}/comments"
    existing = [comment for comment in pages(endpoint) if marker in comment.get("body", "") and comment.get("user", {}).get("login") == "github-actions[bot]"]
    if existing:
        if existing[0]["body"] != body:
            api(f"repos/{repository}/issues/comments/{existing[0]['id']}", method="PATCH", body={"body": body})
    else:
        # Do not retry an ambiguous POST blindly. A rerun searches by the marker.
        api(endpoint, method="POST", body={"body": body})
    return "sent_or_already_present"


def main():
    repository, sha = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]
    run, attempt = os.environ["GITHUB_RUN_ID"], os.environ["GITHUB_RUN_ATTEMPT"]
    url = f"https://github.com/{repository}/actions/runs/{run}/attempts/{attempt}"
    needs = json.loads(os.environ["CD_NEEDS"])
    report = json.loads(os.environ.get("CD_REPORT") or "{}")
    publication = json.loads(os.environ.get("PUBLICATION_REPORT") or "{}")
    registry = json.loads(os.environ.get("REGISTRY_REPORT") or "{}")
    if not report:
        report = publication
    jobs = []
    # Publish a baseline before any network request, even if this reporter is interrupted.
    result, baseline = render(repository, sha, url, needs, report, jobs)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "w", encoding="utf-8") as stream:
        stream.write(baseline)
    try:
        jobs = list(pages(f"repos/{repository}/actions/runs/{run}/attempts/{attempt}/jobs", "jobs"))
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError):
        pass  # The summary below still contains authoritative needs results.
    result, summary = render(repository, sha, url, needs, report, jobs)
    starts = [job["started_at"] for job in jobs if job.get("started_at")]
    duration = seconds(min(starts), dt.datetime.now(dt.timezone.utc).isoformat()) if starts else str(report.get("seconds", "unavailable"))
    summary += f"\nOperation duration: {duration} s\n"
    if publication:
        summary += f"\nPublication: {safe(publication.get('result'))}; compensation: {safe(publication.get('rollback'))}; duration: {safe(publication.get('seconds'))} s\n"
    if registry:
        summary += f"\nProduction marker: {safe(registry.get('result'))}; compensation: {safe(registry.get('rollback'))}; duration: {safe(registry.get('seconds'))} s\n"
    if report.get("reason"):
        summary += f"\nFailure category: {safe(report['reason'])}\n"
    notification = "not_authorized"
    trusted = repository == "PacLeonardo97/pentelho-soundbar" and os.environ.get("GITHUB_REF") == "refs/heads/main" and os.environ.get("CALLER_WORKFLOW") == f"{repository}/.github/workflows/cd.yml@refs/heads/main"
    if trusted:
        try:
            notification = notify(repository, sha, run, attempt, f"Production deployment **{result}**\nRevision: `{sha}`\nDuration: {duration} s\nRollback: {safe(report.get('rollback', 'not_needed'))}\n[Execution]({url})")
        except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError):
            notification = "failed_without_changing_deploy_result"
            print("::warning::Deployment notification failed; original operation result preserved")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "w", encoding="utf-8") as stream:
        stream.write(summary + f"\nNotification: {notification}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
