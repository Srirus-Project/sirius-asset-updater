#!/usr/bin/env python3
"""Wait until a check of a GitHub Actions workflow has passed on the current commit; fail when it has not.

The release gate uses this for the job "CI OK" of ci.yml. Reads GITHUB_REPOSITORY, GITHUB_SHA and GITHUB_TOKEN.
The token needs `actions: read` for the runs of the workflow and `checks: read` for their results.
"""
import argparse
import http.client
import json
import os
import time
import urllib.parse
import urllib.request


def fetch(path, **query):
    api = os.environ.get("GITHUB_API_URL", "https://api.github.com")
    request = urllib.request.Request(
        f"{api}/repos/{os.environ['GITHUB_REPOSITORY']}/{path}?{urllib.parse.urlencode(query)}",
        headers={"Accept": "application/vnd.github+json", "Authorization": f"Bearer {os.environ['GITHUB_TOKEN']}"})
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def state(workflow, check):
    """What is known about the check, and whether that can still change."""
    commit = os.environ["GITHUB_SHA"]
    # The runs come first: GitHub creates a job with `needs` only after those jobs have finished, so nothing but the
    # run itself shows that a result is still to come.
    runs = fetch(f"actions/workflows/{urllib.parse.quote(workflow)}/runs", head_sha=commit, per_page=100)
    # A pull request run belongs to this commit too, but it tests the merge with the target branch.
    runs = [r for r in runs["workflow_runs"] if r["event"] != "pull_request"]
    if not runs:
        return f"{workflow} has not started on this commit, start it by hand if nothing else does", True
    # `filter=all` keeps the results of earlier attempts. One success is enough, whatever other runs of the same
    # commit do: a manual one on a branch and the one for the push to main test the same files.
    suites = {r["check_suite_id"] for r in runs}
    checks = fetch(f"commits/{commit}/check-runs", check_name=check, filter="all", per_page=100)["check_runs"]
    results = [c["conclusion"] for c in checks if c["check_suite"]["id"] in suites]
    if "success" in results:
        return "success", False
    if any(r["status"] != "completed" for r in runs):
        return f"{workflow} is still running", True
    return ", ".join(sorted({str(r) for r in results})) or "missing", False


p = argparse.ArgumentParser(description=__doc__)
p.add_argument("workflow", help="file name of the workflow")
p.add_argument("check", help="name of the job")
p.add_argument("--timeout", type=float, default=1800, help="seconds to wait at most")
p.add_argument("--interval", type=float, default=20, help="seconds between two queries")
a = p.parse_args()
deadline, shown = time.monotonic() + a.timeout, None
while True:
    try:
        result, waiting = state(a.workflow, a.check)
    except (OSError, ValueError, http.client.HTTPException) as error:
        result, waiting = f"the query failed: {error}", True
    if result != shown:
        print(f"{a.check}: {result}", flush=True)
        shown = result
    if not waiting:
        break
    if time.monotonic() + a.interval > deadline:
        raise SystemExit(f"{a.check} has no result after {a.timeout:g} seconds: {result}. "
                         f"Rerun this job after {a.check} has passed.")
    time.sleep(a.interval)
if result != "success":
    raise SystemExit(f"{a.check} has not passed on this commit: {result}. "
                     f"Rerun the failed jobs of {a.workflow}, then this one.")
