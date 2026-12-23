#!/usr/bin/env python3
"""Tests of the architecture check. They build small workspaces that follow the real architecture.toml."""
import copy
import importlib.util
from pathlib import Path
import tempfile
import tomllib
import unittest

scripts = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("check_architecture", scripts / "check-architecture.py")
architecture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(architecture)
RULES = tomllib.loads((scripts / "architecture.toml").read_text(encoding="utf-8"))
ROOT = RULES["workspace"]["root"]
LOG = "pub const ROOT: &str = \"sirius_asset_updater\";\npub const EXPORT: &str = \"sirius_asset_updater::export\";\n"


class Workspace(unittest.TestCase):
    """A complete workspace without exceptions; every test breaks one rule."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Path(directory.name)
        self.rules = copy.deepcopy(RULES)
        self.rules["exceptions"] = {}
        self.manifests = {}
        for short, edges in RULES["edges"].items():
            name = ROOT if short == "root" else RULES["workspace"]["prefix"] + short
            self.manifests[short] = {"name": name, "dependencies": list(edges), "dev-dependencies": []}
        self.write("crates/core/src/log.rs", LOG)
        for short in RULES["edges"]:
            self.write(self.path(short, "src/lib.rs"), "")

    def path(self, short, file):
        return file if short == "root" else f"crates/{short}/{file}"

    def write(self, name, text):
        (self.repo / name).parent.mkdir(parents=True, exist_ok=True)
        (self.repo / name).write_text(text, encoding="utf-8")

    def problems(self, baseline=None):
        for short, manifest in self.manifests.items():
            lines = ["[package]", f'name = "{manifest["name"]}"', 'version = "0.0.0"']
            for table in ("dependencies", "dev-dependencies"):
                lines.append(f"[{table}]")
                for name in manifest[table]:
                    internal = name in self.manifests
                    lines.append(f"{self.manifests[name]['name']}.workspace = true" if internal else f'{name} = "1"')
            lines += manifest.get("more", [])
            if short == "root":
                lines += ["[workspace]", 'members = ["crates/*"]', "[workspace.dependencies]"]
                lines += [f'{m["name"]} = {{ path = "crates/{s}" }}' for s, m in self.manifests.items() if s != "root"]
            self.write(self.path(short, "Cargo.toml"), "\n".join(lines) + "\n")
        return architecture.check(self.repo, self.rules, baseline)[0]

    def expect(self, *parts):
        problems = self.problems()
        self.assertEqual(len(problems), 1, problems)
        for part in parts:
            self.assertIn(part, problems[0])

    def test_complete_workspace_needs_no_exception(self):
        self.manifests["client"]["dev-dependencies"] += ["export", "testkit"]
        self.manifests["storage"]["dev-dependencies"] += ["testkit"]
        self.assertEqual(self.problems(), [])

    def test_crate_edges_match_exactly(self):
        self.manifests["files"]["dependencies"].append("config")
        self.expect("crates/files/Cargo.toml", "files must not depend on config")
        self.manifests["files"]["dependencies"] = []
        self.expect("crates/files/Cargo.toml", "files does not depend on core")

    def test_testkit_and_extra_edges_are_for_tests_only(self):
        self.manifests["jobs"]["dependencies"].append("testkit")
        self.expect("jobs must not depend on testkit")
        self.manifests["jobs"]["dependencies"].remove("testkit")
        self.manifests["jobs"]["dev-dependencies"].append("export")
        self.expect("tests of jobs must not depend on export")

    def test_every_crate_is_known_named_and_a_member(self):
        self.manifests["utils"] = {"name": "sirius-asset-utils", "dependencies": [], "dev-dependencies": []}
        self.write("crates/utils/src/lib.rs", "")
        self.expect("crates/utils/Cargo.toml", "no entry in [edges]")
        self.manifests.pop("utils")
        (self.repo / "crates/utils/Cargo.toml").write_text('[package]\nname = "utils"\n')
        self.assertTrue(any("expected package sirius-asset-utils" in line for line in self.problems()))

    def test_missing_crate_and_crate_outside_the_members(self):
        self.problems()
        root = (self.repo / "Cargo.toml").read_text()
        (self.repo / "Cargo.toml").write_text(root.replace('"crates/*"', '"crates/[!cj]*", "crates/c*"'))
        problems = architecture.check(self.repo, self.rules)[0]
        skipped = {line.split(":")[0] for line in problems if "not in the members" in line}
        self.assertEqual(skipped, {"crates/jobs/Cargo.toml", "crates/journal/Cargo.toml"})
        (self.repo / "crates/jobs/Cargo.toml").unlink()
        self.assertIn("Cargo.toml: crate jobs is missing", architecture.check(self.repo, self.rules)[0])

    def test_engines_have_one_owner(self):
        self.manifests["app"]["dependencies"].append("axum")
        self.expect("crates/app/Cargo.toml", "axum belongs to http and testkit, not to app")
        self.manifests["app"]["dependencies"].remove("axum")
        self.manifests["http"]["dependencies"] += ["axum", "axum-server"]
        self.manifests["testkit"]["dependencies"] += ["axum", "cridecoder"]
        self.assertEqual(self.problems(), [])

    def test_owner_is_found_behind_renames_and_targets(self):
        self.manifests["export"]["more"] = [
            "[target.'cfg(unix)'.dependencies]",
            'decoder = { package = "cridecoder", version = "1", optional = true }',
        ]
        self.expect("crates/export/Cargo.toml", "cridecoder belongs to cri and testkit")
        self.manifests["export"]["more"] = ["[build-dependencies]", 'reqsign-core = "1"']
        self.expect("reqsign-core belongs to storage")

    def test_banned_dependency(self):
        self.manifests["config"]["dev-dependencies"].append("serde_yaml")
        self.expect("crates/config/Cargo.toml", "serde_yaml is banned")

    def test_layout_does_no_io(self):
        for code in (
            "fn f() { std::fs::read(\"x\"); }",
            "use std::{collections::BTreeMap, fs};",
            "use std::{path::Path, env as e};",
            "use ::std::net::*;",
            "use std::*;",
            "async fn f() { tokio::spawn(g()); }",
            "fn f(path: &std::path::Path) -> bool { path.exists() }",
        ):
            with self.subTest(code):
                self.write("crates/layout/src/lib.rs", code)
                self.expect("crates/layout/src/lib.rs:1", "layout must not")
        self.write(
            "crates/layout/src/lib.rs",
            "// std::fs\nconst S: &str = \"std::fs\"; /* std::env /* nested */ tokio::spawn */\n"
            "use std::path::Path;\nfn exists() {}\n#[cfg(test)]\nmod tests { use std::fs; }\n",
        )
        self.assertEqual(self.problems(), [])

    def test_package_identity_stays_in_the_root(self):
        self.write("src/lib.rs", 'const V: &str = env!("CARGO_PKG_VERSION");')
        self.write("crates/client/src/lib.rs", 'const D: &str = env!("CARGO_MANIFEST_DIR");')
        self.assertEqual(self.problems(), [])
        self.write("crates/client/src/lib.rs", '\nconst V: &str = env!("CARGO_PKG_VERSION");')
        self.expect("crates/client/src/lib.rs:2", "only the root package")

    def test_log_targets_are_constants(self):
        for code in (
            "use sirius_asset_core::log;\nfn f() { tracing::info!(target: log::EXPORT, id = 1, \"done\"); }",
            "use sirius_asset_core::log::{ROOT as TARGET};\nfn f() { warn!(name: \"n\", target: TARGET, \"done\"); }",
            "fn f() { tracing::error!(target: sirius_asset_core::log::ROOT, target = 1); }",
            "#[tracing::instrument(skip(a), target = sirius_asset_core::log::ROOT)]\nfn f(a: u8) {}",
            "#[error(\"thiserror\")] struct E;\n#[cfg(test)] fn f() { tracing::info!(\"test\"); }",
        ):
            with self.subTest(code):
                self.write("crates/export/src/lib.rs", code)
                self.assertEqual(self.problems(), [])
        for code, message in (
            ("fn f() { tracing::info!(id = 1, \"target: x\"); }", "log events without target: in lines 1"),
            ("fn f() { info!(\"a\");\ninfo!(\"b\"); }", "log events without target: in lines 1, 2"),
            ("fn f() { let _ = tracing::info_span!(\"s\"); }", "without target"),
            ("#[instrument]\nfn f() {}", "without target"),
            ("fn f() { info!(target: \"sirius_asset_updater\", \"a\"); }", "must be a constant from"),
            ("fn f() { info!(target: \"sirius_asset_export\", \"a\"); }", "unknown log target"),
            ("fn f() { info!(target: sirius_asset_core::log::NONE, \"a\"); }", "must be a constant from"),
            ("const ROOT: &str = \"sirius_asset_updater\";\nfn f() { info!(target: ROOT, \"a\"); }", "must be a constant"),
        ):
            with self.subTest(code):
                self.write("crates/export/src/lib.rs", code)
                self.expect("crates/export/src/lib.rs", message)

    def test_log_constants_have_known_values(self):
        self.write("crates/core/src/log.rs", LOG + 'pub const CLIENT: &str = "sirius_asset_client";\n')
        self.expect("crates/core/src/log.rs", "CLIENT")

    def test_literal_targets_are_a_temporary_right_of_one_package(self):
        self.rules["exceptions"] = {"literal_targets": ["root"], "default_targets": {"src/lib.rs": 1}}
        literal = "const T: &str = \"sirius_asset_updater::export\";\nfn f() { info!(target: T, \"a\"); }\n"
        literal += "fn g() { info!(target: \"sirius_asset_updater\", \"a\"); }\n"
        self.write("src/lib.rs", literal + "fn h() { info!(\"a\"); }\n")
        self.assertEqual(self.problems(), [])
        self.write("src/lib.rs", "fn h() { info!(\"a\"); }\n")
        self.assertEqual(self.problems(), [])  # the event may still move and get its literal then
        self.write("src/lib.rs", "")
        self.assertEqual(len(self.problems()), 2)

    def test_file_size_leaves_tests_out(self):
        limit = self.rules["files"]["max_lines"]
        product = "fn f() {}\n" * (limit - 1)
        tests = "#[cfg(all(test, unix))]\nmod tests {\n" + "    fn t() {}\n" * limit + "}\n"
        self.write("src/lib.rs", product + "mod big;\n" + tests)
        self.write("src/big.rs", "// comment\n" * limit)
        self.assertEqual(self.problems(), [])
        self.write("src/big.rs", "// comment\n" * (limit + 1))
        self.expect("src/big.rs", f"{limit + 1} lines without tests, at most {limit} allowed")

    def test_only_code_that_needs_a_test_build_counts_as_test(self):
        item = "{ x: {\n" + "\n" * 600 + "}, y: 1 }\n"
        for attribute, long in (
            ("#[cfg(test)]", False),
            ("#[cfg(any(test, target_os = \"linux\"))]", True),
            ("#[cfg(not(test))]", True),
            ("#[cfg(all(unix, any(test, all(test, windows))))]", False),
        ):
            with self.subTest(attribute):
                self.write("src/lib.rs", f"{attribute}\nstruct S {item}")
                self.assertEqual(len(self.problems()), int(long))
        for code in (  # what follows a test-only field, statement, arm or item counts again
            "struct S { #[cfg(test)] a: Vec<(u8, u8)>, b: B" + "\n" * 600 + "}",
            "fn f() { #[cfg(test)] let a = A { b: 1 }; g(" + "\n" * 600 + ") }",
            "fn f() { match a { #[cfg(test)] A { b } => {} B => {" + "\n" * 600 + "} } }",
            "#[cfg(test)] use a::{b, c}; fn f() {" + "\n" * 600 + "}",
            "#[cfg(test)] pub(crate) const fn a() {} fn f() {" + "\n" * 600 + "}",
        ):
            with self.subTest(code[:60]):
                self.write("src/lib.rs", code)
                self.assertEqual(len(self.problems()), 1)

    def test_modules_of_test_modules_are_tests(self):
        long = "fn f() {}\n" * 600
        self.write("src/lib.rs", "mod a;\nmod shared;\n#[cfg(test)]\nmod tests;\n#[cfg(test)] mod support { mod deep; }\n")
        self.write("src/a.rs", '#[cfg(test)]\n#[path = "a_tests.rs"]\nmod tests;\n')
        self.write("src/a_tests.rs", "mod beside;\n" + long)
        self.write("src/beside.rs", long)
        self.write("src/tests.rs", 'mod one;\n#[path = "shared.rs"] mod shared;\n' + long)
        self.write("src/tests/one.rs", long)
        self.write("src/support/deep.rs", long)
        self.write("src/shared.rs", "")
        self.write("tests/cli.rs", long)
        self.assertEqual(self.problems(), [])
        self.write("src/shared.rs", long)  # also product code
        self.expect("src/shared.rs")
        self.write("src/shared.rs", "")
        self.write("src/orphan.rs", long)
        self.expect("src/orphan.rs")

    def test_strings_and_lifetimes_do_not_confuse_the_reader(self):
        self.write(
            "src/lib.rs",
            "fn f<'a>(x: &'a str) -> char { let q = '\"'; let b = b'{'; let r = r#\"}} \" info!()\"#; '\\'' }\n"
            "#[cfg(test)]\nmod tests {\n" + "\n" * 600 + "}\n",
        )
        self.assertEqual(self.problems(), [])

    def test_exceptions_excuse_exactly_what_they_name(self):
        self.manifests["root"]["dependencies"] += ["files", "axum"]
        self.write("src/lib.rs", "fn f() { info!(\"a\"); }\n" + "fn f() {}\n" * 600)
        self.assertEqual(len(self.problems()), 4)
        self.rules["exceptions"] = {
            "edges": ["root -> files"],
            "owners": ["root -> axum"],
            "default_targets": {"src/lib.rs": 1},
            "long_files": {"src/lib.rs": 601},
        }
        self.assertEqual(self.problems(), [])
        self.rules["exceptions"]["long_files"]["src/lib.rs"] = 600
        self.expect("src/lib.rs", "601 lines")

    def test_exceptions_only_shrink(self):
        self.rules["exceptions"] = {"owners": ["root -> axum"], "long_files": {"src/lib.rs": 700}}
        self.assertEqual(sum("no longer needed" in line for line in self.problems()), 2)
        self.manifests["root"]["dependencies"].append("axum")
        self.write("src/lib.rs", "fn f() {}\n" * 600)
        self.assertEqual(self.problems(copy.deepcopy(self.rules)), [])
        self.assertEqual(self.problems({"exceptions": {"owners": ["root -> axum"], "long_files": {"src/lib.rs": 800}}}), [])
        for older in ({"owners": ["root -> axum"], "long_files": {"src/lib.rs": 650}}, {"long_files": {"src/lib.rs": 700}}):
            with self.subTest(older):
                problems = self.problems({"exceptions": older})
                self.assertEqual(len(problems), 1)
                self.assertIn("new or larger", problems[0])

    def test_rules_may_have_no_exceptions_at_all(self):
        del self.rules["exceptions"]
        self.assertEqual(self.problems(RULES), [])
        self.manifests["root"]["dependencies"].append("axum")
        self.expect("Cargo.toml", "axum belongs to http and testkit, not to root")

    def test_single_package_has_no_graph(self):
        self.rules["exceptions"] = {"edges": ["root -> files"]}
        self.write("Cargo.toml", f'[package]\nname = "{ROOT}"\n')
        for short in RULES["edges"].keys() - {"root"}:
            for path in (self.repo / "crates" / short).rglob("*.rs"):
                path.unlink()
        self.assertEqual(architecture.check(self.repo, self.rules)[0], [])


if __name__ == "__main__":
    unittest.main()
