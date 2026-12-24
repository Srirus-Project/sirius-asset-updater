//! Stable trees of several profiles: which ones may be configured together, and what happens to one that
//! another region owns.
use super::{
    config, ended,
    failures::{failed, reason},
    open,
    pipeline::{exporting, write_raw_export},
    profile, request, Workers, IDENTITY,
};
use crate::{Engine, EngineConfig, Profile};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_jobs::{Operation, Status};
use sirius_asset_testkit::{catalog::UNITY_PROVIDER, publication};
use std::{collections::BTreeMap, path::Path};

/// Documents of one profile, whose providers publish stable trees below `published`.
fn publishing(root: &Path, name: &str, region: Region, prefixes: &[&str]) -> Profile {
    let directory = root.join("published");
    let providers: Vec<_> = (1..)
        .zip(prefixes)
        .map(|(number, prefix)| {
            format!(
                "{{name: p{number}, prefix: '{prefix}', layout: {{type: stable}}, \
                 backend: {{type: local, directory: {directory:?}}}}}"
            )
        })
        .collect();
    let storage = root.join(format!("{name}-storage.yaml"));
    std::fs::write(&storage, format!("providers: [{}]", providers.join(", "))).unwrap();
    let export = root.join("export.yaml");
    let text = "{input: unused, output: unused, retain_outputs: true, raw_bundles: {mode: only}}";
    std::fs::write(&export, text).unwrap();
    Profile {
        region,
        export_config: Some(export),
        storage_config: Some(storage),
        ..profile()
    }
}
/// The error of a service with these profiles, which must not leave anything behind.
fn refusal(profiles: &[(&str, Region, &[&str])]) -> Option<String> {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let profiles = profiles
        .iter()
        .map(|(name, region, prefixes)| {
            let profile = publishing(root, name, *region, prefixes);
            (name.to_string(), profile)
        })
        .collect::<BTreeMap<_, _>>();
    let error = Engine::prepare(config(root, profiles), IDENTITY).err()?;
    assert!(!root.join("published").exists() && !root.join("state").exists());
    assert!(matches!(error, Error::TargetOverlap(_)), "{error}");
    Some(error.to_string())
}

#[test]
fn regions_with_one_stable_tree_keep_the_service_from_starting() {
    let expected = [
        (
            refusal(&[
                ("en-full", Region::En, &["a"]),
                ("hk-full", Region::Hk, &["a/b"]),
            ]),
            r#"provider "p1" (prefix "a/b") of profile "hk-full" (hk) lies inside provider "p1" (prefix "a") of profile "en-full" (en)"#,
        ),
        (
            refusal(&[
                ("en", Region::En, &["x", "a/b"]),
                ("hk", Region::Hk, &["y", "a"]),
            ]),
            r#"provider "p2" (prefix "a") of profile "hk" (hk) contains provider "p2" (prefix "a/b") of profile "en" (en)"#,
        ),
        // A copied document with a fixed prefix.
        (
            refusal(&[("hk", Region::Hk, &["hk"]), ("jp", Region::Jp, &["hk"])]),
            r#"provider "p1" (prefix "hk") of profile "jp" (jp) has the same place as provider "p1" (prefix "hk") of profile "hk" (hk)"#,
        ),
        (
            refusal(&[("hk", Region::Hk, &["hk", "hk/web"])]),
            r#"provider "p2" (prefix "hk/web") lies inside provider "p1" (prefix "hk")"#,
        ),
    ];
    for (error, text) in expected {
        let expected = format!("stable storage targets overlap: {text}");
        assert_eq!(error.as_deref(), Some(expected.as_str()));
    }
}

#[test]
fn separate_trees_and_shared_ones_of_a_region_are_accepted() {
    for profiles in [
        // One document for all regions.
        &[
            ("en", Region::En, &["{region}"] as &[&str]),
            ("hk", Region::Hk, &["{region}"]),
            ("jp", Region::Jp, &["{region}"]),
        ],
        // The name of a prefix says nothing: here jp has the Japanese catalog of hk.
        &[
            ("en", Region::En, &["en"]),
            ("hk", Region::Hk, &["hk"]),
            ("hk-ja", Region::Hk, &["jp"]),
        ],
        // Two profiles of hk publish to one tree.
        &[
            ("en", Region::En, &["en", "hk2"]),
            ("hk", Region::Hk, &["hk"]),
            ("hk-again", Region::Hk, &["hk"]),
        ],
    ] {
        assert_eq!(refusal(profiles), None);
    }
}

/// Profiles whose trees overlap are looked for after every document was read, so a wrong document is named
/// first.
#[test]
fn a_wrong_document_is_reported_before_an_overlap() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut profiles = BTreeMap::new();
    for (name, region) in [("a", Region::En), ("b", Region::Hk), ("c", Region::Jp)] {
        profiles.insert(name.into(), publishing(root, name, region, &["same"]));
    }
    std::fs::write(root.join("c-storage.yaml"), "providers: []").unwrap();
    let error = Engine::prepare(config(root, profiles), IDENTITY)
        .err()
        .unwrap();
    assert!(matches!(error, Error::Config));
}

/// A service that exports the raw bundles of a JP input to the tree `shared`.
fn raw_export(root: &Path) -> EngineConfig {
    let input = publication::complete(
        &root.join("input"),
        &[("one.bundle", UNITY_PROVIDER, b"UnityFS\0synthetic")],
    );
    write_raw_export(root, "{type: local, directory: unused}");
    write_storage(root, &["shared"]);
    exporting(root, &input)
}
fn write_storage(root: &Path, prefixes: &[&str]) {
    let written = publishing(root, "written", Region::Jp, prefixes);
    std::fs::rename(written.storage_config.unwrap(), root.join("storage.yaml")).unwrap();
}

#[tokio::test]
async fn an_overlap_that_is_edited_in_fails_the_next_job_and_its_dry_run() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let engine = open(raw_export(root)).unwrap();
    let workers = Workers::start(&engine);
    let export = request("export", Operation::Export);
    let ready = || async { engine.dry_run(export.clone()).await.ok().unwrap().ready };
    assert!(ready().await);
    write_storage(root, &["shared", "shared/again"]);
    assert!(!ready().await);
    let job = engine.submit(export.clone(), None).await.unwrap();
    let job = ended(&engine, &job.id).await;
    assert_eq!(reason(&job), ("storage_target_overlap", None, ""));
    assert!(!root.join("published").exists());
    write_storage(root, &["shared", "other"]);
    assert!(ready().await);
    let job = engine.submit(export.clone(), None).await.unwrap();
    assert_eq!(ended(&engine, &job.id).await.status, Status::Completed);
    workers.stop().await;
}

/// Only the tree itself knows that another service publishes another region to it.
#[tokio::test]
async fn a_job_does_not_touch_the_tree_of_another_region() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let settings = raw_export(root);
    let state = root.join("published/shared/_sirius");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("version.json"), r#"{"region": "kr"}"#).unwrap();
    let job = failed(settings, Operation::Export).await;
    let (code, status, step) = reason(&job);
    assert_eq!((code, status), ("storage_region_mismatch", None));
    assert!(step.starts_with("publish"), "{step}");
    let entries = |path: &Path| std::fs::read_dir(path).unwrap().count();
    assert_eq!(
        (entries(&state), entries(&root.join("published/shared"))),
        (1, 1)
    );
}
