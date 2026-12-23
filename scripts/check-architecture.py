#!/usr/bin/env python3
"""Check crate borders and source rules against architecture.toml.

Reads manifests and sources only, without cargo or git, so a plain copy of the tree is enough.
"""
import argparse
from fnmatch import fnmatchcase
import os
from pathlib import Path
import sys
import tomllib

from rust_source import Source, is_literal, literal

MANIFEST_TABLES = ("dependencies", "build-dependencies", "dev-dependencies")


class Package:
    def __init__(self, repo, directory, short, shared, sources):
        self.directory, self.short = directory, short
        self.manifest = tomllib.loads((directory / "Cargo.toml").read_text(encoding="utf-8"))
        self.name = self.manifest["package"]["name"]
        self.file = (directory / "Cargo.toml").relative_to(repo).as_posix()
        self.dependencies = set()  # (dev, package name)
        for table in [self.manifest, *self.manifest.get("target", {}).values()]:
            for kind in MANIFEST_TABLES:
                for key, spec in table.get(kind, {}).items():
                    if isinstance(spec, dict) and spec.get("workspace"):
                        spec = shared.get(key, {})
                    name = spec.get("package", key) if isinstance(spec, dict) else key
                    self.dependencies.add((kind == "dev-dependencies", name))
        self.product, self.tests = self._sources(repo, sources)

    def _sources(self, repo, cache):
        src = self.directory / "src"
        roots = [src / "lib.rs", src / "main.rs", self.directory / "build.rs"]
        roots += [*src.glob("bin/*.rs"), *src.glob("bin/*/main.rs")]
        roots += [self.directory / target["path"] for target in self._targets() if "path" in target]
        state = {}  # a file is test code when every way to it is
        pending = [(path, False, True) for path in roots if path.is_file()]

        def source(path):
            if path not in cache:
                cache[path] = Source(path, path.relative_to(repo).as_posix())
            return cache[path]

        while pending:
            path, test, beside = pending.pop()
            path = Path(os.path.normpath(path))
            if state.get(path) in (False, test):
                continue
            state[path] = test
            base = path.parent if beside or path.name == "mod.rs" else path.with_suffix("")
            for parents, name, override, only_test in source(path).modules:
                nested = base.joinpath(*parents)
                options = [nested / f"{name}.rs", nested / name / "mod.rs"]
                if override:
                    options = [(nested if parents else path.parent) / override]
                pending += [(file, test or only_test, bool(override)) for file in options if file.is_file()]
        for path in src.rglob("*.rs"):  # a file that no module declares gets no discount
            state.setdefault(path, False)
        for folder in ("tests", "benches", "examples"):
            for path in (self.directory / folder).rglob("*.rs"):
                state.setdefault(path, True)
        ordered = sorted(state)
        return [source(p) for p in ordered if not state[p]], [source(p) for p in ordered if state[p]]

    def _targets(self):
        return [self.manifest.get("lib", {}), *self.manifest.get("bin", [])]


class Report:
    """Collects problems and which exceptions the code still needs."""

    def __init__(self, exceptions):
        self.problems, self.exceptions, self.used = [], exceptions, set()

    def problem(self, place, message):
        if (line := f"{place}: {message}") not in self.problems:
            self.problems.append(line)

    def excused(self, kind, key):
        self.used.add((kind, key))
        return key in self.exceptions.get(kind, [])

    def limit(self, kind, source, count, limit, message):
        """An exception raises the limit for one file."""
        if count > limit:
            self.used.add((kind, source.name))
            if count > self.exceptions.get(kind, {}).get(source.name, limit):
                self.problem(source.name, message)

    def unused(self):
        for kind, entries in self.exceptions.items():
            for key in entries:
                if (kind, key) not in self.used:
                    self.problem("scripts/architecture.toml", f"exception {kind} '{key}' is no longer needed, delete it")


def load(repo, rules):
    """All packages by short name, and the problems of the workspace definition itself."""
    root = tomllib.loads((repo / "Cargo.toml").read_text(encoding="utf-8"))
    workspace, prefix = root.get("workspace", {}), rules["workspace"]["prefix"]
    shared, sources, problems = workspace.get("dependencies", {}), {}, []
    members = {path.resolve() for pattern in workspace.get("members", []) if pattern != "." for path in repo.glob(pattern)}
    members = {path for path in members if (path / "Cargo.toml").is_file()} - {repo}
    packages = {"root": Package(repo, repo, "root", shared, sources)}
    for directory in sorted(members | {path.parent for path in repo.glob("crates/*/Cargo.toml")}):
        package = packages[directory.name] = Package(repo, directory, directory.name, shared, sources)
        if directory not in members:
            problems.append(f"{package.file}: not in the members of the workspace, so --workspace skips it")
        if directory.parent != repo / "crates" or package.name != prefix + directory.name:
            problems.append(f"{package.file}: expected package {prefix}{directory.name} in crates/{directory.name}")
    if packages["root"].name != rules["workspace"]["root"]:
        problems.append(f"Cargo.toml: expected package {rules['workspace']['root']}")
    return packages, shared, problems


def check_edges(packages, rules, report):
    names = {package.name: short for short, package in packages.items()}
    for short in sorted(rules["edges"].keys() - packages.keys()):
        report.problem("Cargo.toml", f"crate {short} is missing")
    for short, package in packages.items():
        if short not in rules["edges"]:
            report.problem(package.file, "crate has no entry in [edges]")
            continue
        wanted = set(rules["edges"][short])
        normal = {names[name] for dev, name in package.dependencies if not dev and name in names}
        for other in sorted(normal - wanted):
            if not report.excused("edges", f"{short} -> {other}"):
                report.problem(package.file, f"{short} must not depend on {other}")
        for other in sorted(wanted - normal):
            report.problem(package.file, f"{short} does not depend on {other} as [edges] says")
        extra = {names[name] for dev, name in package.dependencies if dev and name in names} - normal
        for other in sorted(extra - {*rules["dev"]["only"], *rules["dev"].get(short, [])}):
            report.problem(package.file, f"tests of {short} must not depend on {other}")


def check_dependencies(packages, shared, rules, report):
    declared = {(package.file, short, name) for short, package in packages.items() for _, name in package.dependencies}
    declared |= {("Cargo.toml", None, spec.get("package", key) if isinstance(spec, dict) else key) for key, spec in shared.items()}
    for file, short, name in sorted(declared, key=str):
        if any(fnmatchcase(name, pattern) for pattern in rules["banned"]["dependencies"]):
            report.problem(file, f"{name} is banned")
        for pattern, owners in rules["owners"].items():
            if short and fnmatchcase(name, pattern) and short not in owners:
                if not report.excused("owners", f"{short} -> {name}"):
                    report.problem(file, f"{name} belongs to {' and '.join(owners)}, not to {short}")


def check_pure(packages, rules, report):
    for short, rule in rules.get("pure", {}).items():
        forbidden = [path.split("::") for path in rule["paths"]]
        for source in packages[short].product if short in packages else []:
            for index, path in source.paths:
                for entry in forbidden:
                    glob = path[-1] == "*" and entry[: len(path) - 1] == path[:-1]
                    if path[: len(entry)] == entry or glob:
                        report.problem(f"{source.name}:{source.lines[index]}", f"{short} must not use {'::'.join(path[: len(entry)])}")
            for index in range(1, len(source.tokens) - 1):
                before, method, after = source.tokens[index - 1 : index + 2]
                if before == "." and after == "(" and method in rule["methods"] and not source.test[index]:
                    report.problem(f"{source.name}:{source.lines[index]}", f"{short} must not call {method}()")


def check_identity(packages, rules, report):
    for short in sorted(packages.keys() - set(rules["identity"]["crates"])):
        for source in packages[short].product + packages[short].tests:
            for token, line in zip(source.tokens, source.lines):
                if is_literal(token) and "CARGO_PKG_" in token:
                    report.problem(f"{source.name}:{line}", "only the root package knows its name and version")


def check_log_targets(repo, packages, rules, report):
    known, file = rules["log"]["targets"], repo / rules["log"]["constants"]
    constants = Source(file, rules["log"]["constants"]).constants() if file.is_file() else {}
    for name, value in constants.items():
        if value not in known:
            report.problem(rules["log"]["constants"], f"{name} is not one of the known log targets")
    for short, package in packages.items():
        own = {name for source in package.product for name, value in source.constants().items() if value in known}
        for source in package.product:
            default = []
            for line, target in source.log_events():
                place = f"{source.name}:{line}"
                if target is None:
                    default.append(line)
                    # Moved events get a literal first, so the right to use literals lasts as long as these.
                    report.used.add(("literal_targets", short))
                    continue
                path = [token for token in target if token != "::"]
                path = [*source.imports.get(path[0], path[:1]), *path[1:]]
                if path[-2:-1] == [file.stem] and path[-1] in constants:
                    continue
                if is_literal(path[-1]) and literal(path[-1]) not in known:
                    report.problem(place, f"unknown log target {path[-1]}")
                elif not (is_literal(path[-1]) or path[-1] in own) or not report.excused("literal_targets", short):
                    report.problem(place, f"the log target must be a constant from {rules['log']['constants']}")
            message = f"log events without target: in lines {', '.join(map(str, default))}"
            report.limit("default_targets", source, len(default), 0, message)


def check_sizes(packages, rules, report):
    limit = rules["files"]["max_lines"]
    for package in packages.values():
        for source in package.product:
            message = f"{source.length} lines without tests, at most {limit} allowed"
            report.limit("long_files", source, source.length, limit, message)


def check_baseline(rules, baseline, report):
    """Exceptions may disappear or get smaller, compared with an older architecture.toml."""
    for kind, entries in rules.get("exceptions", {}).items():
        old = baseline.get("exceptions", {}).get(kind, {})
        for key in entries:
            if key not in old or isinstance(entries, dict) and entries[key] > old[key]:
                report.problem("scripts/architecture.toml", f"exception {kind} '{key}' is new or larger than before")


def check(repo, rules, baseline=None):
    repo = repo.resolve()
    packages, shared, problems = load(repo, rules)
    exceptions = dict(rules.get("exceptions", {}))
    if len(packages) == 1:  # nothing has moved into a crate yet, so there is no graph to compare
        exceptions.pop("edges", None)
    report = Report(exceptions)
    report.problems += problems
    if len(packages) > 1:
        check_edges(packages, rules, report)
    check_dependencies(packages, shared, rules, report)
    check_pure(packages, rules, report)
    check_identity(packages, rules, report)
    check_log_targets(repo, packages, rules, report)
    check_sizes(packages, rules, report)
    report.unused()
    if baseline is not None:
        check_baseline(rules, baseline, report)
    return report.problems, packages


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, help="older architecture.toml whose exceptions are the upper bound")
    arguments = parser.parse_args()
    repo = Path(__file__).resolve().parents[1]
    rules = tomllib.loads((repo / "scripts/architecture.toml").read_text(encoding="utf-8"))
    baseline = tomllib.loads(arguments.baseline.read_text(encoding="utf-8")) if arguments.baseline else None
    problems, packages = check(repo, rules, baseline)
    for problem in problems:
        print(problem, file=sys.stderr)
    files = sum(len(package.product) for package in packages.values())
    left = sum(len(entries) for entries in rules.get("exceptions", {}).values())
    print(f"{len(packages)} packages, {files} product files, {left} exceptions, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
