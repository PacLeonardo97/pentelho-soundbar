import json
import logging
import sys
import os
import time
import urllib.request
import urllib.error
import urllib.parse

from datetime import datetime, timezone

logger = logging.getLogger("notion-sync")


class SyncError(RuntimeError):
    """Synchronization error safe for public workflow logs."""


PUBLIC_STATUSES = frozenset({
    "Pendente",
    "Executando",
    "Aprovado",
    "Cancelado",
    "Falhou",
    "Merge realizado",
    "PR aberto",
    "PR fechado",
    "Branch criada",
    "Branch removida",
})


def public_status(value):
    if value is None:
        return "unset"

    if isinstance(value, str) and value in PUBLIC_STATUSES:
        return value

    return "redacted"


repository = ""
source = ""
dry_run = True
base_url = ""

metrics = {
    "api_requests": 0,
    "api_retries": 0,
}


def new_counters():
    return {
        "analyzed": 0,
        "updated": 0,
        "unchanged": 0,
        "skipped": 0,
        "preview": 0,
        "errors": 0,
    }


def configure_logging():
    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s | %(levelname)-7s | %(message)s",
        datefmt="%Y-%m-%d %H:%M:%S",
        stream=sys.stdout,
    )


def configure_environment():
    global repository, source, dry_run, base_url

    required = (
        "GITHUB_REPOSITORY",
        "NOTION_DATA_SOURCE_ID",
        "NOTION_TOKEN",
        "NOTION_VERSION",
        "GH_TOKEN",
    )

    missing = [
        name for name in required
        if not os.environ.get(name)
    ]

    if missing:
        raise SyncError(
            "Missing environment variables: "
            + ", ".join(missing)
        )

    repository = os.environ["GITHUB_REPOSITORY"]
    source = os.environ["NOTION_DATA_SOURCE_ID"]
    dry_run = os.environ.get("DRY_RUN") != "false"
    base_url = f"https://github.com/{repository}"

def request(url, headers, method="GET", body=None):
    provider = urllib.parse.urlsplit(url).hostname

    for attempt in range(4):
        metrics["api_requests"] += 1

        if attempt > 0:
            metrics["api_retries"] += 1

        started = time.monotonic()

        logger.info(
            "API request | provider=%s | method=%s | attempt=%d/4",
            provider, method, attempt + 1,
        )
        req = urllib.request.Request(
            url,
            headers=headers,
            method=method,
            data=json.dumps(body).encode()
                if body is not None else None
        )

        try:
            with urllib.request.urlopen(
                req, timeout=30
            ) as response:
                result = json.load(response)

                logger.info(
                    "API response | provider=%s | HTTP=%s | duration=%.3fs",
                    provider,
                    response.status,
                    time.monotonic() - started,
                )

                return result

        except urllib.error.HTTPError as error:
            if error.code in (429, 500, 502, 503, 504):
                if attempt < 3:
                    delay = error.headers.get(
                        "Retry-After", str(2 ** attempt)
                    )
                    wait = (
                        min(60, int(delay))
                        if delay.isdigit() else 5
                    )

                    logger.warning(
                        "API retry | provider=%s | HTTP=%d | wait=%ds",
                        provider, error.code, wait,
                    )

                    time.sleep(wait)
                    continue

            raise SyncError(
                f"{provider} {method} request failed: HTTP {error.code}"
            ) from None

        except (urllib.error.URLError, TimeoutError):
            if attempt == 3:
                raise SyncError(
                    f"{provider} {method} request failed: network error"
                ) from None

            wait = 2 ** attempt

            logger.warning(
                "Network retry | provider=%s | wait=%ds",
                provider, wait,
            )

            time.sleep(wait)

def notion(path, method="GET", body=None):
    return request(
        f"https://api.notion.com/v1/{path}",
        {
            "Authorization": "Bearer " + os.environ["NOTION_TOKEN"],
            "Notion-Version": os.environ["NOTION_VERSION"],
            "Content-Type": "application/json"
        },
        method,
        body
    )

def github(path):
    return request(
        f"https://api.github.com/repos/{repository}/{path}",
        {
            "Authorization": "Bearer " + os.environ["GH_TOKEN"],
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28"
        }
    )

def github_pages(path, key=None):
    page = 1
    separator = "&" if "?" in path else "?"

    while True:
        result = github(
            f"{path}{separator}per_page=100&page={page}"
        )

        items = result[key] if key else result

        logger.info(
            "GitHub pagination | page=%d | items=%d",
            page, len(items),
        )

        yield from items

        if len(items) < 100:
            break

        page += 1

def notion_tasks():
    query = {"page_size": 100}

    while True:
        result = notion(
            f"data_sources/{source}/query",
            "POST",
            query
        )

        logger.info(
            "Notion pagination | tasks=%d | has_more=%s",
            len(result["results"]),
            result["has_more"],
        )

        yield from result["results"]

        if not result["has_more"]:
            break

        query["start_cursor"] = result["next_cursor"]

def text_value(prop):
    return "".join(
        item.get("plain_text", "")
        for item in prop.get("rich_text", [])
    ).strip()

def select_value(value):
    return {"select": {"name": value}}

def url_value(value):
    return {"url": value}

def current_value(prop):
    kind = prop["type"]
    value = prop.get(kind)

    if kind == "select":
        return value.get("name") if value else None

    return value

def desired_value(prop):
    if "select" in prop:
        return prop["select"]["name"]

    return prop.get("url")

def validate_schema():
    schema = notion(f"data_sources/{source}")

    expected = {
        "Branch recomendada": "rich_text",
        "Branch GitHub": "url",
        "Pull Request": "url",
        "Último commit": "url",
        "Status GitHub": "select",
        "Status CI": "select",
        "Última sincronização": "date"
    }

    for name, kind in expected.items():
        prop = schema["properties"].get(name)

        if not prop or prop["type"] != kind:
            raise SyncError(
                f"Invalid Notion property: {name}"
            )

def ci_status(run):
    if not run:
        return "Pendente"

    status = run.get("status")
    conclusion = run.get("conclusion")

    if status == "in_progress":
        return "Executando"

    if status != "completed":
        return "Pendente"

    if conclusion == "success":
        return "Aprovado"

    if conclusion == "cancelled":
        return "Cancelado"

    if conclusion in (
        "failure",
        "timed_out",
        "action_required",
        "startup_failure"
    ):
        return "Falhou"

    return "Pendente"


def synchronize(counters=None):
    if counters is None:
        counters = new_counters()

    logger.info("Synchronization started")
    logger.info("Repository: %s", repository)
    logger.info("Event: %s", public_event())
    logger.info("Mode: %s", "DRY RUN" if dry_run else "APPLY")

    logger.info("Validating Notion schema")
    validate_schema()
    logger.info("Notion schema validated")

    logger.info("Fetching GitHub branches")

    branches = {
        branch["name"]: branch["commit"]["sha"]
        for branch in github_pages("branches")
    }

    logger.info("GitHub branches loaded: %d", len(branches))
    logger.info("Fetching GitHub pull requests")

    prs = {}

    for pr in github_pages("pulls?state=all"):
        head_repo = pr["head"].get("repo") or {}

        if head_repo.get("full_name", "").lower() != repository.lower():
            continue

        branch = pr["head"]["ref"]
        prs.setdefault(branch, []).append(pr)

    logger.info(
        "GitHub pull requests loaded: %d",
        sum(len(items) for items in prs.values()),
    )

    ci_cache = {}

    def latest_ci(branch, sha):
        if not sha:
            return None

        key = (branch, sha)

        if key not in ci_cache:
            logger.info("Fetching CI status | sha=%s", sha[:12])

            query = urllib.parse.urlencode({
                "branch": branch,
                "head_sha": sha
            })

            runs = list(github_pages(
                f"actions/workflows/ci.yml/runs?{query}",
                "workflow_runs"
            ))

            ci_cache[key] = max(
                runs,
                key=lambda run: (
                    run["created_at"],
                    run.get("run_attempt", 1),
                    run["id"]
                ),
                default=None
            )

        return ci_cache[key]

    logger.info("Fetching and reconciling Notion tasks")

    for task in notion_tasks():
        counters["analyzed"] += 1

        task_number = counters["analyzed"]

        logger.info("Processing task #%d", task_number)

        props = task["properties"]
        branch = text_value(props["Branch recomendada"])

        if not branch:
            counters["skipped"] += 1

            logger.info(
                "Task #%d skipped | reason=no recommended branch",
                task_number,
            )

            continue

        candidates = prs.get(branch, [])
        open_prs = [
            pr for pr in candidates
            if pr["state"] == "open"
        ]

        pr = max(
            open_prs or candidates,
            key=lambda item: item["number"],
            default=None
        )

        exists = branch in branches
        sha = branches.get(branch)

        logger.info(
            "Task #%d | branch_exists=%s | pull_request=%s",
            task_number,
            exists,
            pr["number"] if pr else "none",
        )

        if pr and not sha:
            sha = pr["head"]["sha"]

        branch_url = (
            f"{base_url}/tree/"
            f"{urllib.parse.quote(branch, safe='/')}"
        )

        updates = {}

        if pr:
            updates["Pull Request"] = url_value(
                pr["html_url"]
            )

            if pr.get("merged_at"):
                github_status = "Merge realizado"
            elif pr["state"] == "open":
                github_status = "PR aberto"
            elif not exists:
                github_status = "Branch removida"
            else:
                github_status = "PR fechado"

        elif exists:
            github_status = "Branch criada"
            updates["Pull Request"] = url_value(None)

        elif current_value(props["Branch GitHub"]) == branch_url:
            github_status = "Branch removida"

        else:
            counters["skipped"] += 1

            logger.info(
                "Task #%d skipped | reason=no matching GitHub metadata",
                task_number,
            )

            continue

        updates["Status GitHub"] = select_value(
            github_status
        )

        updates["Branch GitHub"] = url_value(
            branch_url if exists else None
        )

        if sha:
            updates["Último commit"] = url_value(
                f"{base_url}/commit/{sha}"
            )

            updates["Status CI"] = select_value(
                ci_status(latest_ci(branch, sha))
            )

        changes = {
            name: value
            for name, value in updates.items()
            if current_value(props[name]) != desired_value(value)
        }

        if not changes:
            counters["unchanged"] += 1

            logger.info("Task #%d unchanged", task_number)

            continue

        for name, value in changes.items():
            previous = current_value(props[name])
            desired = desired_value(value)

            if name in ("Status GitHub", "Status CI"):
                logger.info(
                    "Task #%d | property=%s | previous=%s | desired=%s",
                    task_number,
                    name,
                    public_status(previous),
                    public_status(desired),
                )
            else:
                logger.info(
                    "Task #%d | property=%s | action=%s",
                    task_number,
                    name,
                    "clear" if desired is None else "update",
                )

        if dry_run:
            counters["preview"] += 1

            logger.info(
                "Task #%d previewed | no changes persisted",
                task_number,
            )

            continue

        changes["Última sincronização"] = {
            "date": {
                "start": datetime.now(
                    timezone.utc
                ).isoformat()
            }
        }

        notion(
            f"pages/{task['id']}",
            "PATCH",
            {"properties": changes}
        )

        counters["updated"] += 1

        logger.info(
            "Task #%d updated successfully",
            task_number,
        )

        time.sleep(0.35)

    logger.info(
        "Synchronization summary | %s",
        json.dumps(counters, sort_keys=True),
    )

    return counters


def public_event():
    event = os.environ.get("GITHUB_EVENT_NAME", "local")

    allowed_events = {
        "create",
        "delete",
        "push",
        "workflow_run",
        "workflow_dispatch",
        "schedule",
        "local",
    }

    return event if event in allowed_events else "other"


def render_summary(counters, duration, success):
    result = "Success" if success else "Failure"
    mode = "DRY RUN" if dry_run else "APPLY"
    event = public_event()

    processed = sum(
        counters[name]
        for name in (
            "updated",
            "unchanged",
            "skipped",
            "preview",
        )
    )

    incomplete = max(
        0,
        counters["analyzed"] - processed,
    )

    lines = [
        "## Notion Task Sync",
        "",
        f"**Result:** {result}",
        "",
        f"**Mode:** {mode}",
        "",
        f"**Event:** {event}",
        "",
        "### Task reconciliation",
        "",
        "| Metric | Count |",
        "| --- | ---: |",
        f"| Analyzed | {counters['analyzed']} |",
        f"| Updated | {counters['updated']} |",
        f"| Unchanged | {counters['unchanged']} |",
        f"| Skipped | {counters['skipped']} |",
        f"| Previewed | {counters['preview']} |",
        f"| Incomplete | {incomplete} |",
        f"| Execution errors | {counters['errors']} |",
        "",
        "### API and performance",
        "",
        "| Metric | Value |",
        "| --- | ---: |",
        f"| API requests | {metrics['api_requests']} |",
        f"| API retries | {metrics['api_retries']} |",
        f"| Total duration | {duration:.2f}s |",
        "",
    ]

    if not success:
        lines.extend([
            "> Synchronization did not complete.",
            "> Consult the workflow logs for details.",
            "",
        ])

    return "\n".join(lines) + "\n"


def write_summary(counters, duration, success):
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")

    if not summary_path:
        logger.info(
            "GitHub Step Summary unavailable in local execution"
        )
        return

    with open(
        summary_path,
        "a",
        encoding="utf-8",
    ) as output:
        output.write(
            render_summary(counters, duration, success)
        )

    logger.info("GitHub Step Summary written")


def main():
    configure_logging()

    started = time.monotonic()
    counters = new_counters()
    success = False

    metrics["api_requests"] = 0
    metrics["api_retries"] = 0

    try:
        configure_environment()
        synchronize(counters)
        success = True

    except Exception as error:
        counters["errors"] += 1

        if isinstance(error, SyncError):
            logger.error(
                "Synchronization failed: %s",
                error,
            )
        else:
            logger.error(
                "Synchronization failed | error_type=%s",
                type(error).__name__,
            )

    finally:
        duration = time.monotonic() - started

        logger.info(
            "Final counters | %s",
            json.dumps(counters, sort_keys=True),
        )

        logger.info(
            "API metrics | %s",
            json.dumps(metrics, sort_keys=True),
        )

        logger.info(
            "Total duration: %.3fs",
            duration,
        )

        try:
            write_summary(counters, duration, success)
        except OSError:
            logger.warning(
                "Unable to write GitHub Step Summary"
            )

    return 0 if success else 1


if __name__ == "__main__":
    sys.exit(main())
