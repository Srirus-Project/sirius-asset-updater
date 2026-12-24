//! `scripts/compare-export.py` against real exports and publications of the program.
#![cfg(unix)]
mod golden_support;

use golden_support::{export_tree, program::Sandbox};
use sha2::{Digest, Sha256};
use std::{fs, process::Command};

fn compare(sandbox: &Sandbox, old: &str, new: &str) -> (Option<i32>, String) {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/compare-export.py");
    let output = Command::new("python3")
        .arg(script)
        .args([sandbox.path(old), sandbox.path(new)])
        .output()
        .expect("python3 runs the comparison script");
    let text = String::from_utf8(output.stdout).unwrap();
    (output.status.code(), text)
}

fn change_one_byte(sandbox: &Sandbox, file: &str) {
    let path = sandbox.path(file);
    let mut bytes = fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(path, bytes).unwrap();
}

fn reverse_lines(sandbox: &Sandbox, file: &str) {
    let text = sandbox.read(file);
    let lines: String = text.lines().rev().map(|line| format!("{line}\n")).collect();
    assert_ne!(text, lines);
    sandbox.write(file, lines);
}

#[test]
fn two_exports_are_equal_until_one_byte_changes() {
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    for output in ["old", "new"] {
        let config = format!(
            "input: download\noutput: {output}\nretain_outputs: true\nraw_bundles: {{mode: only}}\n"
        );
        sandbox.write("export.yaml", config);
        assert_eq!(sandbox.run(&["export", "export.yaml"]).code, Some(0));
    }
    reverse_lines(&sandbox, "new/resources.jsonl");
    let (code, text) = compare(&sandbox, "old", "new");
    assert_eq!(
        (code, text.as_str()),
        (Some(0), "7 files compared, 0 differences\n")
    );

    for file in golden_support::transcript::files(&sandbox.path("new")) {
        let original = fs::read(sandbox.path("new").join(&file)).unwrap();
        change_one_byte(&sandbox, &format!("new/{file}"));
        let (code, text) = compare(&sandbox, "old", "new");
        assert!(code == Some(1) && text.contains(&file), "{file}: {text}");
        sandbox.write(&format!("new/{file}"), original);
    }
    sandbox.write("new/extra", "");
    let (code, text) = compare(&sandbox, "old", "new");
    assert_eq!(code, Some(1));
    assert!(text.starts_with("only in NEW: extra\n"), "{text}");
    assert_eq!(compare(&sandbox, "old", "absent").0, Some(2));
}

#[test]
fn two_stable_publications_are_equal_until_one_byte_changes() {
    const LIST: &str = "assets/_sirius/files.jsonl";
    let sandbox = Sandbox::new();
    export_tree::write(&sandbox, "stable/names.json", "export");
    for target in ["old", "new"] {
        let config = format!(
            "input: export\nregion: jp\nstorage:\n\x20 providers:\n\
             \x20   - {{name: local, layout: {{type: stable}}, backend: {{type: local, directory: {target}}}}}\n"
        );
        sandbox.write("publish.yaml", config);
        assert_eq!(sandbox.run(&["publish", "publish.yaml"]).code, Some(0));
    }
    let lists = (format!("old/{LIST}"), format!("new/{LIST}"));
    let version = "new/assets/_sirius/version.json";
    let digest = |list: &str| hex::encode(Sha256::digest(sandbox.read(list)));
    let in_order = digest(&lists.1);
    reverse_lines(&sandbox, &lists.1);
    let text = sandbox.read(version);
    let reversed = text.replacen(&in_order, &digest(&lists.1), 1);
    assert_ne!(text, reversed);
    sandbox.write(version, reversed);
    // Publication ID, completion time and the digest of the list differ; everything else is the same.
    let (code, text) = compare(&sandbox, "old", "new");
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(compare(&sandbox, &lists.0, &lists.1).0, Some(0));

    let text = sandbox.read(version);
    let changed = text.replacen("\"files\": ", "\"files\": 1", 1);
    assert_ne!(text, changed);
    sandbox.write(version, changed);
    assert_eq!(compare(&sandbox, "old", "new").0, Some(1));
    sandbox.write(version, text);

    change_one_byte(&sandbox, &lists.1);
    let (code, text) = compare(&sandbox, &lists.0, &lists.1);
    assert_eq!(code, Some(1));
    assert!(text.starts_with("record "), "{text}");
    assert_eq!(compare(&sandbox, "old", "new").0, Some(1));
}
