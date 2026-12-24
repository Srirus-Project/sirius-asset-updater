#!/usr/bin/env python3
"""Tests of the commands in docs/STABLE_LAYOUT.md that find the objects to delete."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import tempfile
import unittest

DOCUMENT = Path(__file__).resolve().parents[1] / "docs/STABLE_LAYOUT.md"
# Names that a locale can sort in another order than their bytes.
LISTED = ["ui/stamp_a_b.png", "ui/stamp_b.png", "ui/Stamp-a.png", "ui/stamp.assets/sprite/x.png", "ui/日本語 1.png"]
UNLISTED = ["ui/stamp_a.png", "ui/stamp.assets/sprite/x y.png", "old/日本語.png"]


def commands():
    section = DOCUMENT.read_text(encoding="utf-8").split("\n### Objects that no manifest lists\n")[1]
    return section.split("```sh\n")[1].split("```")[0]


@unittest.skipUnless(shutil.which("jq"), "jq is not installed")
class UnlistedObjects(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        for key in [*LISTED, *UNLISTED, "_sirius/version.json"]:
            path = self.directory / "tree" / key
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        self.manifest = self.directory / "tree/_sirius/files.jsonl"
        self.manifest.write_text("".join(json.dumps({"path": key}) + "\n" for key in LISTED), encoding="utf-8")

    def run_commands(self, **environment):
        script = commands()
        for name, path in [("/path/to/prefix", "tree"), ("/tmp/listed", "listed")]:
            self.assertIn(name, script)
            script = script.replace(name, f"'{self.directory / path}'")
        return subprocess.run(["sh", "-c", script], env={**os.environ, **environment}, capture_output=True, timeout=60)

    def test_only_unlisted_objects_are_printed_in_every_locale(self):
        for locale in ["C", "C.UTF-8", "en_US.UTF-8"]:
            with self.subTest(locale=locale):
                result = self.run_commands(LC_ALL=locale)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(sorted(result.stdout.decode().splitlines()), sorted(UNLISTED))

    def test_nothing_is_printed_without_a_complete_manifest(self):
        def stops(**environment):
            result = self.run_commands(**environment)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, b"")

        programs = self.directory / "programs"
        programs.mkdir()
        (programs / "jq").write_text("#!/bin/sh\nexit 127\n")
        (programs / "jq").chmod(0o755)
        stops(PATH=f"{programs}:{os.environ['PATH']}")
        complete = self.manifest.read_text(encoding="utf-8")
        self.manifest.write_text(complete[:-10], encoding="utf-8")
        stops()
        self.manifest.write_text("")
        stops()
        self.manifest.unlink()
        stops()


if __name__ == "__main__":
    unittest.main()
