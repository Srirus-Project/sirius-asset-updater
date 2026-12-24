#!/usr/bin/env python3
"""Tests of release-notes.py."""
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest

SCRIPT = Path(__file__).resolve().with_name("release-notes.py")
ROOT = SCRIPT.parents[1]
COMPARE = "**Full changelog**: https://github.com/Srirus-Project/sirius-asset-updater/compare/"
CHANGELOG = """# Changelog

## Unreleased

- Not yet.

## 1.2.0

- First line,
  continued.
  - Nested item, also
    continued
    twice.
- Next item.

### Details
Paragraph after a heading,
continued.

- `cafe\u0301`

  ```yaml
  key: value
  other: value
  ```
  After the block,
  continued.

| Key | Value |
| --- | --- |
| a | b |

## 1.2.0-rc.1

- Candidate.

## Notes without a version

- Something else.

## 1.1.0

## 1.0.0

- First release.
"""


class ReleaseNotes(unittest.TestCase):
    def notes(self, *version, changelog=None):
        command = [sys.executable, str(SCRIPT), *version]
        with tempfile.TemporaryDirectory() as directory:
            if changelog is not None:
                path = Path(directory) / "CHANGELOG.md"
                path.write_text(changelog, encoding="utf-8")
                command += ["--changelog", str(path)]
            return subprocess.run(command, capture_output=True, encoding="utf-8", timeout=30)

    def test_published_versions_of_this_repository(self):
        result = self.notes("1.2.9")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(result.stdout.startswith("- Bundle paths may contain spaces inside a path segment."))
        self.assertTrue(result.stdout.endswith(f"receipts stay valid.\n\n{COMPARE}v1.2.8...v1.2.9\n"))
        result = self.notes("1.2.8")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(result.stdout.startswith("- Bundle paths may contain `&`, `+`,"))
        self.assertTrue(result.stdout.endswith(f"\n\n{COMPARE}v1.2.7...v1.2.8\n"))
        self.assertNotIn("\n## ", result.stdout)

    def test_version_of_the_manifest_is_the_default(self):
        version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
        given = CHANGELOG.replace("## 1.2.0\n", f"## {version}\n")
        result = self.notes(changelog=given)
        self.assertTrue(result.stdout.startswith("- First line,"), result.stderr)
        self.assertNotEqual(self.notes(changelog="# Changelog\n").returncode, 0)

    def test_wrapped_lines_are_joined_up_to_the_next_heading_and_the_link_names_the_version_before(self):
        self.assertEqual(self.notes("1.2.0", changelog=CHANGELOG).stdout,
                         "- First line, continued.\n  - Nested item, also continued twice.\n- Next item.\n"
                         "\n### Details\nParagraph after a heading, continued.\n\n- `cafe\u0301`\n"
                         "\n  ```yaml\n  key: value\n  other: value\n  ```\n  After the block, continued.\n"
                         "\n| Key | Value |\n| --- | --- |\n| a | b |\n"
                         f"\n{COMPARE}v1.2.0-rc.1...v1.2.0\n")
        self.assertEqual(self.notes("1.2.0-rc.1", changelog=CHANGELOG).stdout,
                         f"- Candidate.\n\n{COMPARE}v1.1.0...v1.2.0-rc.1\n")
        self.assertEqual(self.notes("1.0.0", changelog=CHANGELOG).stdout, "- First release.\n")

    def test_missing_empty_and_repeated_sections_are_errors(self):
        for version, changelog in [
            ("9.9.9", None),
            ("1.2", CHANGELOG),
            ("v1.2.0", CHANGELOG),
            ("1.1.0", CHANGELOG),
            ("1.2.0", CHANGELOG + "\n## 1.2.0\n\n- Again.\n"),
        ]:
            with self.subTest(version=version):
                result = self.notes(version, changelog=changelog)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, "")
                self.assertIn(f"'## {version}'", result.stderr)


if __name__ == "__main__":
    unittest.main()
