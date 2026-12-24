#!/usr/bin/env python3
"""Check crate borders and source rules against architecture.toml.

Reads manifests and sources only, without cargo or git, so a plain copy of the tree is enough.
"""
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


class Report(list):
    """Problems in the order in which they were found, each of them once."""

    def problem(self, place, message):
        if (line := f"{place}: {message}") not in self:
            self.append(line)


def load(repo, rules, report):
    """All packages by short name, and the dependencies they share."""
    root = tomllib.loads((repo / "Cargo.toml").read_text(encoding="utf-8"))
    workspace, prefix = root.get("workspace", {}), rules["workspace"]["prefix"]
    shared, sources = workspace.get("dependencies", {}), {}
    members = {path.resolve() for pattern in workspace.get("members", []) if pattern != "." for path in repo.glob(pattern)}
    members = {path for path in members if (path / "Cargo.toml").is_file()} - {repo}
    packages = {"root": Package(repo, repo, "root", shared, sources)}
    for directory in sorted(members | {path.parent for path in repo.glob("crates/*/Cargo.toml")}):
        package = packages[directory.name] = Package(repo, directory, directory.name, shared, sources)
        if directory not in members:
            report.problem(package.file, "not in the members of the workspace, so --workspace skips it")
        if directory.parent != repo / "crates" or package.name != prefix + directory.name:
            report.problem(package.file, f"expected package {prefix}{directory.name} in crates/{directory.name}")
    if packages["root"].name != rules["workspace"]["root"]:
        report.problem("Cargo.toml", f"expected package {rules['workspace']['root']}")
    return packages, shared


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


def check_log_events(repo, packages, rules, report):
    layer = repo / rules["log"]["filter"]
    written = Source(layer, rules["log"]["filter"]).strings_of("PERMITTED") if layer.is_file() else []
    known, file = rules["log"]["targets"], repo / rules["log"]["constants"]
    constants = Source(file, rules["log"]["constants"]).constants() if file.is_file() else {}
    for name, value in constants.items():
        if value not in known:
            report.problem(rules["log"]["constants"], f"{name} is not one of the known log targets")
    for package in packages.values():
        for source in package.product:
            default = []
            for line, target, fields in source.log_events():
                for field in fields:
                    if field not in written:
                        message = f"the log drops the field {field}; permit it in {rules['log']['filter']} or remove it"
                        report.problem(f"{source.name}:{line}", message)
                if target is None:
                    default.append(line)
                    continue
                path = [token for token in target if token != "::"]
                path = [*source.imports.get(path[0], path[:1]), *path[1:]]
                if path[-2:-1] == [file.stem] and path[-1] in constants:
                    continue
                message = f"the log target must be a constant from {rules['log']['constants']}"
                if is_literal(path[-1]) and literal(path[-1]) not in known:
                    message = f"unknown log target {path[-1]}"
                report.problem(f"{source.name}:{line}", message)
            if default:
                report.problem(source.name, f"log events without target: in lines {', '.join(map(str, default))}")


def check_sizes(packages, rules, report):
    limit = rules["files"]["max_lines"]
    for package in packages.values():
        for source in package.product:
            if source.length > limit:
                report.problem(source.name, f"{source.length} lines without tests, at most {limit} allowed")


def check(repo, rules):
    repo, report = repo.resolve(), Report()
    packages, shared = load(repo, rules, report)
    check_edges(packages, rules, report)
    check_dependencies(packages, shared, rules, report)
    check_pure(packages, rules, report)
    check_identity(packages, rules, report)
    check_log_events(repo, packages, rules, report)
    check_sizes(packages, rules, report)
    return report, packages


def main():
    repo = Path(__file__).resolve().parents[1]
    rules = tomllib.loads((repo / "scripts/architecture.toml").read_text(encoding="utf-8"))
    problems, packages = check(repo, rules)
    for problem in problems:
        print(problem, file=sys.stderr)
    files = sum(len(package.product) for package in packages.values())
    print(f"{len(packages)} packages, {files} product files, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
