import importlib.util
import io
import json
import os
import unittest
import urllib.error

from pathlib import Path
from unittest.mock import MagicMock, patch, mock_open


SCRIPT = Path(__file__).resolve().parents[1] / "notion-sync.py"

SPEC = importlib.util.spec_from_file_location(
    "notion_sync",
    SCRIPT,
)

sync = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(sync)


class NotionSyncTests(unittest.TestCase):

    def setUp(self):
        sync.repository = "owner/repository"
        sync.source = "private-source"
        sync.base_url = "https://github.com/owner/repository"
        sync.dry_run = True

        sync.metrics.update({
            "api_requests": 0,
            "api_retries": 0,
        })

        self.env = {
            "GITHUB_REPOSITORY": sync.repository,
            "NOTION_DATA_SOURCE_ID": sync.source,
            "NOTION_TOKEN": "private-notion-token",
            "NOTION_VERSION": "2025-09-03",
            "GH_TOKEN": "private-github-token",
        }

    def task(self, branch="feat/example"):
        return {
            "id": "private-task-id",
            "properties": {
                "Branch recomendada": {
                    "type": "rich_text",
                    "rich_text": [
                        {"plain_text": branch}
                    ],
                },
                "Branch GitHub": {
                    "type": "url",
                    "url": None,
                },
                "Pull Request": {
                    "type": "url",
                    "url": None,
                },
                "Último commit": {
                    "type": "url",
                    "url": None,
                },
                "Status GitHub": {
                    "type": "select",
                    "select": None,
                },
                "Status CI": {
                    "type": "select",
                    "select": None,
                },
                "Última sincronização": {
                    "type": "date",
                    "date": None,
                },
            },
        }

    def branch(self):
        return {
            "name": "feat/example",
            "commit": {"sha": "a" * 40},
        }

    def pr(self, state="open", merged=False):
        return {
            "number": 18,
            "state": state,
            "merged_at": "2026-12-18" if merged else None,
            "html_url": sync.base_url + "/pull/18",
            "head": {
                "repo": {"full_name": sync.repository},
                "ref": "feat/example",
                "sha": "a" * 40,
            },
        }

    def run_sync(self, tasks, branches=(), prs=(), runs=()):
        def github_pages(path, key=None):
            if path == "branches":
                return iter(branches)

            if path == "pulls?state=all":
                return iter(prs)

            if path.startswith("actions/workflows/ci.yml/runs?"):
                return iter(runs)

            raise AssertionError("Unexpected GitHub request")

        with (
            patch.object(sync, "validate_schema"),
            patch.object(
                sync,
                "github_pages",
                side_effect=github_pages,
            ),
            patch.object(
                sync,
                "notion_tasks",
                return_value=iter(tasks),
            ),
            patch.object(sync, "notion") as notion,
            patch.object(sync.time, "sleep"),
        ):
            counters = sync.synchronize()
            return counters, notion

    def test_missing_environment(self):
        with patch.dict(os.environ, {}, clear=True):
            with self.assertRaises(RuntimeError):
                sync.configure_environment()

    def test_dry_run_default(self):
        with patch.dict(os.environ, self.env, clear=True):
            sync.configure_environment()
            self.assertTrue(sync.dry_run)

    def test_explicit_apply(self):
        with patch.dict(
            os.environ,
            {**self.env, "DRY_RUN": "false"},
            clear=True,
        ):
            sync.configure_environment()
            self.assertFalse(sync.dry_run)

    def test_invalid_dry_run_remains_safe(self):
        with patch.dict(
            os.environ,
            {**self.env, "DRY_RUN": "invalid"},
            clear=True,
        ):
            sync.configure_environment()
            self.assertTrue(sync.dry_run)

    def test_ci_status_mapping(self):
        cases = [
            (None, "Pendente"),
            ({"status": "queued"}, "Pendente"),
            ({"status": "in_progress"}, "Executando"),
        ]

        for conclusion, expected in [
            ("success", "Aprovado"),
            ("failure", "Falhou"),
            ("cancelled", "Cancelado"),
            ("timed_out", "Falhou"),
            ("startup_failure", "Falhou"),
            ("action_required", "Falhou"),
        ]:
            cases.append((
                {
                    "status": "completed",
                    "conclusion": conclusion,
                },
                expected,
            ))

        for run, expected in cases:
            with self.subTest(run=run):
                self.assertEqual(sync.ci_status(run), expected)

    def test_http_success(self):
        response = MagicMock()
        response.status = 200
        response.read.return_value = b'{"ok": true}'

        with patch.object(
            sync.urllib.request,
            "urlopen",
        ) as urlopen:
            urlopen.return_value.__enter__.return_value = response

            result = sync.request(
                "https://api.notion.com/v1/test",
                {},
            )

        self.assertEqual(result, {"ok": True})
        self.assertEqual(sync.metrics["api_requests"], 1)
        self.assertEqual(sync.metrics["api_retries"], 0)

    def test_http_retry(self):
        error = urllib.error.HTTPError(
            "https://api.notion.com/v1/test",
            429,
            "Rate limited",
            {"Retry-After": "1"},
            None,
        )

        response = MagicMock()
        response.__enter__.return_value.status = 200
        response.__enter__.return_value.read.return_value = b"{}"

        with (
            patch.object(
                sync.urllib.request,
                "urlopen",
                side_effect=[error, response],
            ),
            patch.object(sync.time, "sleep") as sleep,
        ):
            self.assertEqual(
                sync.request(
                    "https://api.notion.com/v1/test",
                    {},
                ),
                {},
            )

        sleep.assert_called_once_with(1)
        self.assertEqual(sync.metrics["api_requests"], 2)
        self.assertEqual(sync.metrics["api_retries"], 1)

    def test_http_permanent_failure(self):
        error = urllib.error.HTTPError(
            "https://api.notion.com/v1/test",
            401,
            "Unauthorized",
            {},
            None,
        )

        with patch.object(
            sync.urllib.request,
            "urlopen",
            side_effect=error,
        ) as urlopen:
            with self.assertRaisesRegex(RuntimeError, "HTTP 401"):
                sync.request(
                    "https://api.notion.com/v1/test",
                    {},
                )

        self.assertEqual(urlopen.call_count, 1)
        self.assertEqual(sync.metrics["api_retries"], 0)

    def test_network_retry_exhaustion(self):
        with (
            patch.object(
                sync.urllib.request,
                "urlopen",
                side_effect=TimeoutError(),
            ) as urlopen,
            patch.object(sync.time, "sleep") as sleep,
        ):
            with self.assertRaisesRegex(
                RuntimeError,
                "network error",
            ):
                sync.request(
                    "https://api.notion.com/v1/test",
                    {},
                )

        self.assertEqual(urlopen.call_count, 4)
        self.assertEqual(sleep.call_count, 3)
        self.assertEqual(sync.metrics["api_retries"], 3)

    def test_github_pagination(self):
        first = list(range(100))
        second = [100]

        with patch.object(
            sync,
            "github",
            side_effect=[first, second],
        ) as github:
            result = list(sync.github_pages("branches"))

        self.assertEqual(result, list(range(101)))
        self.assertEqual(github.call_count, 2)

    def test_notion_pagination(self):
        responses = [
            {
                "results": [{"id": "1"}],
                "has_more": True,
                "next_cursor": "cursor",
            },
            {
                "results": [{"id": "2"}],
                "has_more": False,
            },
        ]

        with patch.object(
            sync,
            "notion",
            side_effect=responses,
        ) as notion:
            result = list(sync.notion_tasks())

        self.assertEqual(len(result), 2)
        self.assertEqual(notion.call_count, 2)

    def test_task_without_branch_is_skipped(self):
        counters, notion = self.run_sync([self.task("")])

        self.assertEqual(counters["skipped"], 1)
        notion.assert_not_called()

    def test_unknown_branch_is_skipped(self):
        counters, notion = self.run_sync([self.task()])

        self.assertEqual(counters["skipped"], 1)
        notion.assert_not_called()

    def test_dry_run_never_patches(self):
        counters, notion = self.run_sync(
            [self.task()],
            branches=[self.branch()],
        )

        self.assertEqual(counters["preview"], 1)
        self.assertEqual(counters["updated"], 0)
        notion.assert_not_called()

    def test_branch_created(self):
        sync.dry_run = False

        counters, notion = self.run_sync(
            [self.task()],
            branches=[self.branch()],
        )

        self.assertEqual(counters["updated"], 1)

        args = notion.call_args.args

        self.assertEqual(args[1], "PATCH")
        props = args[2]["properties"]

        self.assertEqual(
            props["Status GitHub"]["select"]["name"],
            "Branch criada",
        )

        self.assertIn("Última sincronização", props)

    def test_open_pull_request(self):
        sync.dry_run = False

        counters, notion = self.run_sync(
            [self.task()],
            branches=[self.branch()],
            prs=[self.pr()],
        )

        self.assertEqual(counters["updated"], 1)

        props = notion.call_args.args[2]["properties"]

        self.assertEqual(
            props["Status GitHub"]["select"]["name"],
            "PR aberto",
        )

    def test_merged_pull_request(self):
        sync.dry_run = False

        counters, notion = self.run_sync(
            [self.task()],
            prs=[self.pr("closed", merged=True)],
        )

        self.assertEqual(counters["updated"], 1)

        props = notion.call_args.args[2]["properties"]

        self.assertEqual(
            props["Status GitHub"]["select"]["name"],
            "Merge realizado",
        )

    def test_removed_branch(self):
        sync.dry_run = False

        task = self.task()

        task["properties"]["Branch GitHub"]["url"] = (
            sync.base_url + "/tree/feat/example"
        )

        counters, notion = self.run_sync([task])

        self.assertEqual(counters["updated"], 1)

        props = notion.call_args.args[2]["properties"]

        self.assertEqual(
            props["Status GitHub"]["select"]["name"],
            "Branch removida",
        )

        self.assertIsNone(props["Branch GitHub"]["url"])

    def test_unchanged_task(self):
        task = self.task()
        props = task["properties"]

        props["Branch GitHub"]["url"] = (
            sync.base_url + "/tree/feat/example"
        )

        props["Último commit"]["url"] = (
            sync.base_url + "/commit/" + "a" * 40
        )

        props["Status GitHub"]["select"] = {
            "name": "Branch criada",
        }

        props["Status CI"]["select"] = {
            "name": "Pendente",
        }

        counters, notion = self.run_sync(
            [task],
            branches=[self.branch()],
        )

        self.assertEqual(counters["unchanged"], 1)
        notion.assert_not_called()

    def test_private_metadata_not_logged(self):
        with self.assertLogs("notion-sync", level="INFO") as logs:
            self.run_sync(
                [self.task()],
                branches=[self.branch()],
            )

        output = "\n".join(logs.output)

        for private in (
            "private-task-id",
            "private-source",
            "private-notion-token",
            "private-github-token",
            "feat/example",
        ):
            self.assertNotIn(private, output)

    def test_summary_success(self):
        counters = sync.new_counters()
        counters["analyzed"] = 1
        counters["updated"] = 1

        summary = sync.render_summary(counters, 1.5, True)

        self.assertIn("**Result:** Success", summary)
        self.assertIn("| Updated | 1 |", summary)
        self.assertIn("| Incomplete | 0 |", summary)

    def test_summary_failure(self):
        counters = sync.new_counters()
        counters["analyzed"] = 2
        counters["updated"] = 1
        counters["errors"] = 1

        summary = sync.render_summary(counters, 1.5, False)

        self.assertIn("**Result:** Failure", summary)
        self.assertIn("| Incomplete | 1 |", summary)
        self.assertIn("| Execution errors | 1 |", summary)

    def test_summary_write(self):
        with (
            patch.dict(
                os.environ,
                {"GITHUB_STEP_SUMMARY": "mock-summary"},
            ),
            patch("builtins.open", mock_open()) as output,
        ):
            sync.write_summary(
                sync.new_counters(),
                1.0,
                True,
            )

        output.assert_called_once_with(
            "mock-summary",
            "a",
            encoding="utf-8",
        )

        output().write.assert_called_once()

    def test_main_success(self):
        with (
            patch.object(sync, "configure_environment"),
            patch.object(sync, "configure_logging"),
            patch.object(sync, "synchronize"),
            patch.object(sync, "write_summary") as summary,
        ):
            self.assertEqual(sync.main(), 0)

        self.assertTrue(summary.call_args.args[2])

    def test_main_failure_preserves_partial_results(self):
        def fail(counters):
            counters["analyzed"] = 2
            counters["updated"] = 1
            raise RuntimeError("Controlled failure")

        with (
            patch.object(sync, "configure_environment"),
            patch.object(sync, "configure_logging"),
            patch.object(sync, "synchronize", side_effect=fail),
            patch.object(sync, "write_summary") as summary,
            self.assertLogs("notion-sync", level="ERROR"),
        ):
            self.assertEqual(sync.main(), 1)

        counters, duration, success = summary.call_args.args

        self.assertFalse(success)
        self.assertEqual(counters["updated"], 1)
        self.assertEqual(counters["errors"], 1)


    def test_private_status_is_redacted(self):
        task = self.task()

        task["properties"]["Status GitHub"]["select"] = {
            "name": "private-custom-status",
        }

        with self.assertLogs("notion-sync", level="INFO") as logs:
            self.run_sync(
                [task],
                branches=[self.branch()],
            )

        output = "\\n".join(logs.output)

        self.assertNotIn("private-custom-status", output)
        self.assertIn("previous=redacted", output)

    def test_unexpected_error_message_is_redacted(self):
        with (
            patch.object(sync, "configure_environment"),
            patch.object(sync, "configure_logging"),
            patch.object(
                sync,
                "synchronize",
                side_effect=RuntimeError("private-error-message"),
            ),
            patch.object(sync, "write_summary"),
            self.assertLogs("notion-sync", level="ERROR") as logs,
        ):
            self.assertEqual(sync.main(), 1)

        output = "\\n".join(logs.output)

        self.assertNotIn("private-error-message", output)
        self.assertIn("error_type=RuntimeError", output)

    def test_unknown_event_is_redacted(self):
        with patch.dict(
            os.environ,
            {"GITHUB_EVENT_NAME": "private-event"},
        ):
            self.assertEqual(sync.public_event(), "other")

            summary = sync.render_summary(
                sync.new_counters(),
                1.0,
                True,
            )

        self.assertNotIn("private-event", summary)
        self.assertIn("**Event:** other", summary)


if __name__ == "__main__":
    unittest.main()
