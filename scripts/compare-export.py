#!/usr/bin/env python3
"""Compare the results of two program versions byte by byte.

    compare-export.py OLD NEW

OLD and NEW are two directories (retained exports or stable publications) or two stable key
lists (`_sirius/files.jsonl`). Every difference is printed. Exit code: 0 equal, 1 different,
2 wrong usage or unreadable input.

Only what differs between two runs of one version is not compared:
- the order of the records in `resources.jsonl`, because parallel workers finish in any order, and in
  `_sirius/files.jsonl`, which 1.2.9 and earlier wrote in that order;
- in `_sirius/version.json` the publication ID, the completion time and the digests of the journal
  and of the manifest, which contain that order.
"""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import sys

RECORDS = ("resources.jsonl", "_sirius/files.jsonl")
VERSION = "_sirius/version.json"


def is_file(name, special):
    return name == special or name.endswith("/" + special)


def tree(root):
    """Relative path of every entry below root that is not a directory."""
    def fail(error):
        raise error

    found = {}
    for directory, directories, files in os.walk(root, onerror=fail):
        links = [name for name in directories if (Path(directory) / name).is_symlink()]
        for name in files + links:
            path = Path(directory) / name
            found[path.relative_to(root).as_posix()] = path
    return found


def same_bytes(old, new):
    if old.stat().st_size != new.stat().st_size:
        return False
    with old.open("rb") as a, new.open("rb") as b:
        while chunk := a.read(1 << 20):
            if chunk != b.read(1 << 20):
                return False
        return not b.read(1)


def by_name(lines):
    """Records keyed by the source of a resource or the key of a published file."""
    names = {}
    for line in lines.elements():
        try:
            record = json.loads(line)
            name = record.get("path") or record.get("source")
        except (ValueError, AttributeError):
            name = None
        names.setdefault(str(name or f"unreadable record {line!r}"), []).append(line)
    return names


def compare_records(old, new):
    """Whole lines are compared, so a changed byte outside of the JSON values counts too."""
    a = Counter(old.read_bytes().splitlines(keepends=True))
    b = Counter(new.read_bytes().splitlines(keepends=True))
    if a == b:
        return []
    a, b = by_name(a - b), by_name(b - a)
    differences = []
    for name in sorted(a.keys() | b.keys()):
        kind = "differs" if name in a and name in b else "only in OLD" if name in a else "only in NEW"
        differences.append(f"record {kind}: {name}")
    return differences


def without_run(path):
    version = json.loads(path.read_bytes())
    for owner, name in [
        (version, "publication_id"),
        (version, "completed_at"),
        (version.get("verification", {}), "journal_sha256"),
        (version.get("manifest", {}), "sha256"),
    ]:
        # A missing field is a difference, a different value is not.
        if name in owner:
            owner[name] = "ignored"
    return json.dumps(version)


def compare_trees(old, new):
    a, b = tree(old), tree(new)
    differences = [f"only in OLD: {name}" for name in a.keys() - b.keys()]
    differences += [f"only in NEW: {name}" for name in b.keys() - a.keys()]
    for name in a.keys() & b.keys():
        x, y = a[name], b[name]
        if any(path.is_symlink() or not path.is_file() for path in (x, y)):
            differences.append(f"not a regular file: {name}")
        elif any(is_file(name, records) for records in RECORDS):
            differences += [f"{name}: {text}" for text in compare_records(x, y)]
        elif is_file(name, VERSION):
            if without_run(x) != without_run(y):
                differences.append(f"differs: {name}")
        elif not same_bytes(x, y):
            differences.append(f"differs: {name}")
    return sorted(differences), len(a.keys() | b.keys())


def main():
    parser = argparse.ArgumentParser(description="Compare two exports, publications or stable key lists.")
    parser.add_argument("old", type=Path, metavar="OLD")
    parser.add_argument("new", type=Path, metavar="NEW")
    a = parser.parse_args()
    if a.old.is_dir() and a.new.is_dir():
        differences, count = compare_trees(a.old, a.new)
        compared = f"{count} files"
    elif a.old.is_file() and a.new.is_file():
        differences = compare_records(a.old, a.new)
        compared = "2 key lists"
    else:
        parser.error("OLD and NEW must be two directories or two files")
    # An empty input would otherwise look like a successful comparison.
    if a.old.is_dir() and not count:
        parser.error("both directories are empty")
    for difference in differences:
        print(difference)
    print(f"{compared} compared, {len(differences)} differences")
    return 1 if differences else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError) as error:
        print(f"cannot compare: {error}", file=sys.stderr)
        sys.exit(2)
