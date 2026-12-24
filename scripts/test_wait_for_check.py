#!/usr/bin/env python3
"""Tests of wait-for-check.py against a small imitation of the GitHub API on the loopback interface."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import unittest
from urllib.parse import parse_qs, urlsplit

SCRIPT = Path(__file__).resolve().with_name("wait-for-check.py")
TOKEN = "synthetic-token"
API = "/repos/example/project"


def run(number, *attempts, event="push", finished=True):
    """A run and the conclusion of "CI OK" in each of its attempts. GitHub creates that check only once the jobs it
    needs have finished, so the newest attempt of an unfinished run has none."""
    return {"check_suite_id": number, "event": event, "status": "completed" if finished else "in_progress",
            "attempts": attempts}


def running(number, *attempts, event="push"):
    return run(number, *attempts, event=event, finished=False)


class WaitForCheck(unittest.TestCase):
    def wait(self, *answers, timeout="5"):
        """Gives one list of runs per query, the last one again and again. An integer is an HTTP error."""
        requests, queries = [], []

        class Api(BaseHTTPRequestHandler):
            def do_GET(self):
                url = urlsplit(self.path)
                requests.append((url.path, parse_qs(url.query), self.headers["Authorization"]))
                if url.path == f"{API}/actions/workflows/ci.yml/runs":
                    queries.append(answers[min(len(queries), len(answers) - 1)])
                    body = queries[-1] if isinstance(queries[-1], int) else {"workflow_runs": queries[-1]}
                else:
                    body = {"check_runs": [{"check_suite": {"id": r["check_suite_id"]}, "conclusion": conclusion}
                                           for r in queries[-1] for conclusion in r["attempts"]]}
                self.send_response(body if isinstance(body, int) else 200)
                self.end_headers()
                if not isinstance(body, int):
                    self.wfile.write(json.dumps(body).encode())

            def log_message(self, *args):
                pass

        server = HTTPServer(("127.0.0.1", 0), Api)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            env = {**os.environ, "GITHUB_API_URL": f"http://127.0.0.1:{server.server_port}", "GITHUB_TOKEN": TOKEN,
                   "GITHUB_REPOSITORY": "example/project", "GITHUB_SHA": "c0ffee", "no_proxy": "127.0.0.1"}
            result = subprocess.run(
                [sys.executable, str(SCRIPT), "ci.yml", "CI OK", "--interval", "0.01", "--timeout", timeout],
                env=env, capture_output=True, text=True, timeout=60)
        finally:
            server.shutdown()
            server.server_close()
        self.assertNotIn(TOKEN, result.stdout + result.stderr)
        for path, query, authorization in requests:
            self.assertEqual(authorization, f"Bearer {TOKEN}")
            if path == f"{API}/commits/c0ffee/check-runs":
                self.assertEqual((query["check_name"], query["filter"]), (["CI OK"], ["all"]))
            else:
                self.assertEqual((path, query["head_sha"]), (f"{API}/actions/workflows/ci.yml/runs", ["c0ffee"]))
        return result, len(queries)

    def assert_passes(self, *answers):
        result, queries = self.wait(*answers)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(queries, len(answers))

    def assert_fails(self, *answers):
        result, queries = self.wait(*answers)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("CI OK has not passed on this commit", result.stderr)
        self.assertEqual(queries, len(answers))

    def assert_gives_up(self, answer, reason):
        result, _ = self.wait(answer, timeout="0.2")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"CI OK has no result after 0.2 seconds: {reason}", result.stderr)

    def test_waits_through_missing_and_unfinished_runs_and_failed_queries(self):
        self.assert_passes([], 502, [running(1)], [run(1, "success")])

    def test_any_other_conclusion_fails_when_nothing_is_running(self):
        for conclusion in ["failure", "cancelled", "skipped", "timed_out"]:
            with self.subTest(conclusion=conclusion):
                self.assert_fails([run(1, conclusion)])
        self.assert_fails([run(1, "failure"), run(2, "cancelled")])

    def test_a_finished_run_without_the_check_fails(self):
        self.assert_fails([run(1)])

    def test_one_success_is_enough_whatever_the_other_runs_do(self):
        passed = run(1, "success", event="workflow_dispatch")
        for other in [running(2), run(2, "failure"), run(2, "cancelled"), run(2)]:
            with self.subTest(other=other):
                self.assert_passes([other, passed])
        self.assert_passes([running(1, "success")])
        self.assert_passes([run(1, "failure", "success")])

    def test_a_failure_does_not_decide_while_another_run_can_still_pass(self):
        failed = run(1, "failure", event="workflow_dispatch")
        self.assert_passes([running(2), failed], [run(2, "success"), failed])
        self.assert_fails([running(2), failed], [run(2, "failure"), failed])
        self.assert_passes([running(1, "failure")], [run(1, "failure", "success")])

    def test_pull_request_runs_do_not_count(self):
        merged = run(2, "success", event="pull_request")
        self.assert_gives_up([merged], "ci.yml has not started on this commit")
        self.assert_fails([merged, run(1, "failure")])
        self.assert_passes([run(2, "failure", event="pull_request"), run(1, "success")])

    def test_the_time_limit_names_the_reason(self):
        self.assert_gives_up([], "ci.yml has not started on this commit")
        self.assert_gives_up([running(1)], "ci.yml is still running")
        self.assert_gives_up(403, "the query failed: HTTP Error 403")


if __name__ == "__main__":
    unittest.main()
