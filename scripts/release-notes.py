#!/usr/bin/env python3
"""Print the text of the GitHub release: the CHANGELOG.md section of the version and a comparison link."""
import argparse
from pathlib import Path
import re
import tomllib

root = Path(__file__).resolve().parents[1]
manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
p = argparse.ArgumentParser(description=__doc__)
p.add_argument("version", nargs="?", default=manifest["package"]["version"], help="default: the version in Cargo.toml")
p.add_argument("--changelog", type=Path, default=root / "CHANGELOG.md")
a = p.parse_args()
heading = f"## {a.version}"
lines = a.changelog.read_text(encoding="utf-8").splitlines()
if lines.count(heading) != 1:
    raise SystemExit(f"{a.changelog.name} needs exactly one section with the heading '{heading}'")
section = lines[lines.index(heading) + 1:]
end = next((i for i, line in enumerate(section) if line.startswith("## ")), len(section))
notes = "\n".join(section[:end]).strip()
if not notes:
    raise SystemExit(f"The section '{heading}' in {a.changelog.name} is empty")
print(notes)
# The newest version comes first in the changelog, so the next heading names the one before this release.
previous = next((m[1] for line in section[end:] if (m := re.fullmatch(r"## (\d+\.\d+\.\d+\S*)", line))), None)
if previous:
    repository = manifest["workspace"]["package"]["repository"]
    print(f"\n**Full changelog**: {repository}/compare/v{previous}...v{a.version}")
