#!/usr/bin/env python3
"""Rules for the files in .github that actionlint does not check. They are read as text, because Python has no YAML
parser of its own and all of them use the same two-space layout."""
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import textwrap
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
WORKFLOWS = {path.name: path.read_text(encoding="utf-8") for path in (ROOT / ".github/workflows").glob("*.yml")}
PUBLISHES = "startsWith(github.ref, 'refs/tags/v') || inputs.publish"


def jobs(name):
    """Job id -> text of the job."""
    parts = re.split(r"^  ([\w-]+):\n", WORKFLOWS[name].split("\njobs:\n", 1)[1], flags=re.MULTILINE)
    return dict(zip(parts[1::2], parts[2::2]))


def value(job, key):
    """A setting of the job itself, or None."""
    found = re.search(rf"^    {key}: (.*)$", job, flags=re.MULTILINE)
    return found and found[1]


def permissions(job):
    """Lines of the permission block of a job."""
    found = re.search(r"^    permissions:\n((?:      .*\n)+)", job, flags=re.MULTILINE)
    return [line.strip() for line in found[1].splitlines()] if found else []


class Workflows(unittest.TestCase):
    def test_ci_ok_needs_every_other_job_and_none_is_conditional(self):
        ci = jobs("ci.yml")
        summary = ci.pop("ci-ok")
        self.assertGreater(len(ci), 1)
        self.assertEqual(sorted(value(summary, "needs").strip("[]").split(", ")), sorted(ci))
        self.assertEqual((value(summary, "name"), value(summary, "if")), ("CI OK", "always()"))
        for job, text in ci.items():
            self.assertIsNone(value(text, "if"), job)

    def test_only_pull_request_runs_are_cancelled(self):
        for name in ["ci.yml", "docker.yml"]:
            self.assertRegex(WORKFLOWS[name], r"\n  group: [\w-]+-\$\{\{ github\.event\.pull_request\.number \|\| .*"
                                              r"github\.run_id \}\}\n  cancel-in-progress: "
                                              r"\$\{\{ github\.event_name == 'pull_request' \}\}\n", name)

    def test_every_publication_waits_for_the_gate(self):
        self.assertIn('wait-for-check.py ci.yml "CI OK" --timeout 1800\n', jobs("release-gate.yml")["gate"])
        reads = ["contents: read", "checks: read", "actions: read"]
        for name in ["release.yml", "docker.yml"]:
            gate, publish = jobs(name)["gate"], jobs(name)["publish"]
            self.assertEqual(value(gate, "uses"), "./.github/workflows/release-gate.yml")
            self.assertEqual(permissions(gate), reads)
            self.assertEqual(value(publish, "needs"), "[gate, build]")
        self.assertEqual(permissions(jobs("release-gate.yml")["gate"]), reads)

    def test_only_publishing_jobs_can_write(self):
        writers = {}
        for name, text in WORKFLOWS.items():
            self.assertIn("\npermissions:\n  contents: read\n\n", text, name)
            for job, body in jobs(name).items():
                writers.update({(name, job): p for p in permissions(body) if p.endswith(": write")})
            self.assertEqual(text.count(": write\n"), sum(file == name for file, _ in writers), name)
        self.assertEqual(writers, {("docker.yml", "publish"): "packages: write",
                                   ("release.yml", "publish"): "contents: write"})

    def test_the_published_image_is_the_tested_one(self):
        docker = jobs("docker.yml")
        self.assertEqual(value(docker["gate"], "if"), PUBLISHES)
        self.assertEqual(docker["build"].count(f"        if: {PUBLISHES}\n"), 2)
        self.assertEqual(value(docker["publish"], "if"), "${{ !cancelled() && needs.gate.result == 'success' "
                                                         "&& needs.build.result == 'success' }}")
        steps = ["build-push-action@", "smoke-container.py", "docker save ", "upload-artifact@"]
        self.assertEqual(sorted(steps, key=docker["build"].index), steps)
        self.assertNotIn("push: true", docker["build"])
        self.assertNotIn("build-push-action", docker["publish"])

    def test_the_published_image_has_no_cached_packages(self):
        """A cached runtime stage would keep old root certificates and an old FFmpeg."""
        build = jobs("docker.yml")["build"]
        self.assertIn("\n          pull: true\n          no-cache-filters: runtime\n", build)
        stages = re.findall(r"^FROM .* AS (\S+)$", (ROOT / "Dockerfile").read_text(encoding="utf-8"), re.MULTILINE)
        self.assertEqual(stages[-1], "runtime")

    def test_a_release_uses_the_changelog_and_marks_prereleases(self):
        self.assertIn("run: python3 scripts/release-notes.py\n", jobs("release-gate.yml")["gate"])
        publish = jobs("release.yml")["publish"]
        self.assertIn("run: python3 scripts/release-notes.py > release-notes.md\n", publish)
        self.assertIn("\n          body_path: release-notes.md\n", publish)
        self.assertNotIn("generate_release_notes", publish)
        self.assertIn("\n          prerelease: ${{ contains(github.ref_name, '-') }}\n", publish)
        self.assertIn("\n          make_latest: ${{ !contains(github.ref_name, '-') }}\n", publish)

    def test_the_checksums_name_the_release_assets(self):
        publish = jobs("release.yml")["publish"]
        self.assertIn("\n          path: artifacts\n          merge-multiple: true\n", publish)
        for asset in ["*.tar.gz", "*.zip", "SHA256SUMS-${{ github.ref_name }}.txt"]:
            self.assertIn(f"\n            artifacts/{asset}\n", publish)
        if not shutil.which("sha256sum"):
            self.skipTest("no sha256sum")
        script = re.search(r"- name: Generate checksums\n        run: \|\n((?: {10}.*\n)+)", publish)[1]
        names = ["a-linux-x64.tar.gz", "a-macos-arm64.tar.gz", "a-windows-x64.zip"]
        with tempfile.TemporaryDirectory() as root:
            directory = Path(root, "artifacts")
            directory.mkdir()
            for name in names:
                directory.joinpath(name).write_text(name)
                directory.joinpath(name + ".sha256").write_text("not a release asset")
            subprocess.run(["bash", "-e", "-c", textwrap.dedent(script)], cwd=root, check=True,
                           env={**os.environ, "GITHUB_REF_NAME": "v1.2.3"}, stdout=subprocess.DEVNULL)
            lines = directory.joinpath("SHA256SUMS-v1.2.3.txt").read_text().splitlines()
        self.assertEqual([line.split(maxsplit=1)[1] for line in lines], names)

    def test_actions_are_pinned_and_checkouts_keep_no_token(self):
        for name, text in WORKFLOWS.items():
            actions = [a for a in re.findall(r"^\s+(?:- )?uses: (.*)$", text, flags=re.MULTILINE) if a[0] != "."]
            for action in actions:
                self.assertRegex(action, r"^[\w./-]+@[0-9a-f]{40} # (v\d+\.\d+\.\d+|stable)$", name)
            checkouts = re.findall(r"uses: actions/checkout@.*\n +with:\n((?: {10}.*\n)+)", text)
            self.assertEqual(len(checkouts), text.count("uses: actions/checkout@"), name)
            for settings in checkouts:
                self.assertIn("persist-credentials: false\n", settings, name)

    def test_every_job_on_a_runner_has_a_time_limit(self):
        for name in WORKFLOWS:
            for job, text in jobs(name).items():
                self.assertEqual(bool(value(text, "timeout-minutes")), bool(value(text, "runs-on")), f"{name}: {job}")


class Dependabot(unittest.TestCase):
    def test_exact_pins_have_a_group_of_their_own(self):
        """An update of these crates can change exported files, so it must not hide among the others."""
        pins = set()
        for path in [ROOT / "Cargo.toml", *ROOT.glob("crates/*/Cargo.toml")]:
            manifest = tomllib.loads(path.read_text(encoding="utf-8"))
            for table in [manifest, manifest.get("workspace", {}), *manifest.get("target", {}).values()]:
                for kind in ["dependencies", "dev-dependencies", "build-dependencies"]:
                    for name, spec in table.get(kind, {}).items():
                        version = spec if isinstance(spec, str) else spec.get("version", "")
                        if version.startswith("="):
                            pins.add(name if isinstance(spec, str) else spec.get("package", name))
        self.assertTrue(pins)
        text = (ROOT / ".github/dependabot.yml").read_text(encoding="utf-8")
        group = re.search(r"^      exact-pins:\n        patterns:\n((?:          - .*\n)+)", text, flags=re.MULTILINE)
        self.assertEqual(group[1].replace("- ", "").split(), sorted(pins))
        self.assertLess(text.index("      exact-pins:"), text.index("      cargo-minor-patch:"))


if __name__ == "__main__":
    unittest.main()
