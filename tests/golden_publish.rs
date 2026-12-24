//! Goldens of `publish`: versioned trees, and the keys and manifests of the stable layout.
#![cfg(unix)]
mod golden_support;

use golden_support::{export_tree, fixture, program::Sandbox, transcript::Transcript};
use std::collections::BTreeMap;

/// `publish` configuration with one local provider that has the given settings.
fn config(provider: &str, storage: &str) -> String {
    format!(
        "input: export\n\
         region: jp\n\
         storage:\n\
         \x20 providers:\n\
         \x20   - name: local\n\
         \x20     backend: {{type: local, directory: published}}\n\
         {provider}{storage}"
    )
}

fn publish(sandbox: &Sandbox, golden: &mut Transcript, title: &str, config: &str) {
    sandbox.write("publish.yaml", config);
    golden.section(title, "");
    golden.command(&sandbox.run(&["publish", "publish.yaml"]));
}

#[test]
fn versioned_publications_are_complete_trees() {
    let sandbox = Sandbox::new();
    export_tree::write(&sandbox, "stable/release-1.json", "export");
    let mut golden = sandbox.transcript();
    let base = "      public_base_url: https://assets.example/{region}\n";
    publish(&sandbox, &mut golden, "first", &config(base, ""));
    golden.tree("published", &[]);
    std::fs::remove_dir_all(sandbox.path("published")).unwrap();
    let remove = config(
        "      prefix: game/files\n",
        "  remove_local_after_upload: true\n",
    );
    publish(
        &sandbox,
        &mut golden,
        "export removed after upload",
        &remove,
    );
    golden.tree("published", &[]);
    assert!(!sandbox.path("export").exists());
    export_tree::write(&sandbox, "stable/release-1.json", "export");
    publish(
        &sandbox,
        &mut golden,
        "destination inside the export",
        &config("", "").replace("directory: published", "directory: export/published"),
    );
    std::fs::remove_dir_all(sandbox.path("export")).unwrap();
    export_tree::write(&sandbox, "stable/release-2.json", "export");
    publish(&sandbox, &mut golden, "failed resource", &config("", ""));
    golden.check("publish/versioned");
}

#[test]
fn stable_keys_follow_the_recorded_names() {
    let sandbox = Sandbox::new();
    export_tree::write(&sandbox, "stable/names.json", "export");
    let mut golden = sandbox.transcript();
    for (title, layout) in [
        ("default options", "{type: stable}"),
        (
            "original case, other prefixes",
            "{type: stable, lowercase: false, strip_prefixes: [Packages, Assets]}",
        ),
    ] {
        let config = config(&format!("      layout: {layout}\n"), "");
        publish(&sandbox, &mut golden, title, &config);
        golden.file("published/assets/_sirius/files.jsonl");
        golden.file("published/assets/_sirius/version.json");
        // The manifest names every object; the listing proves that they were written.
        golden.tree("published", &["assets/_sirius/version.json"]);
        std::fs::remove_dir_all(sandbox.path("published")).unwrap();
    }
    golden.check("publish/stable-names");
}

#[test]
fn stable_publications_update_in_place() {
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    let config = |options: &str| {
        let layout = format!("      layout: {{type: stable{options}}}\n");
        config(&format!("      prefix: \"game/{{region}}\"\n{layout}"), "")
    };
    let mut release = |title: &str, description: &str, options: &str| {
        let _ = std::fs::remove_dir_all(sandbox.path("export"));
        export_tree::write(&sandbox, description, "export");
        publish(&sandbox, &mut golden, title, &config(options));
        golden.tree("published", &["game/jp/_sirius/version.json"]);
        golden.file("published/game/jp/_sirius/files.jsonl");
        golden.file("published/game/jp/_sirius/version.json");
    };
    let (first, second) = ("stable/release-1.json", "stable/release-2.json");
    release("first release", first, "");
    release("the same release again", first, "");
    release("failed resource without an allowance", second, "");
    let partial = ", max_failed_resources: 1";
    release("failed resource keeps its files", second, partial);
    let prune = ", max_failed_resources: 1, prune: true";
    release("files of the first release again", first, prune);
    release("retired files are pruned", second, prune);
    golden.check("publish/stable-updates");
}

#[test]
fn stable_trees_of_1_2_9_are_updated_in_place() {
    let sandbox = Sandbox::new();
    export_tree::write(&sandbox, "stable/upgrade.json", "export");
    let restore_old_tree = || {
        let _ = std::fs::remove_dir_all(sandbox.path("published"));
        let text = std::fs::read(fixture("stable/tree-1.2.9.json")).unwrap();
        let files: BTreeMap<String, String> = sonic_rs::from_slice(&text).unwrap();
        for (key, content) in files {
            sandbox.write(&format!("published/assets/{key}"), content);
        }
    };
    let keep = config("      layout: {type: stable}\n", "");
    let prune = config("      layout: {type: stable, prune: true}\n", "");
    let version = "assets/_sirius/version.json";
    let mut golden = sandbox.transcript();
    restore_old_tree();
    publish(&sandbox, &mut golden, "without prune", &keep);
    golden.tree("published", &[version]);
    golden.file("published/assets/_sirius/files.jsonl");
    golden.file(&format!("published/{version}"));
    // The new manifest does not list the old keys, so nothing deletes them any more.
    publish(&sandbox, &mut golden, "prune afterwards", &prune);
    golden.tree("published", &[version]);
    restore_old_tree();
    publish(&sandbox, &mut golden, "prune at once", &prune);
    golden.tree("published", &[version]);
    golden.check("publish/stable-upgrade");
}
