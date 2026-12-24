//! Exports that copied bundles and decoded nothing.
use super::*;
use crate::{
    raw_bundles::{Config, Reason, KIND},
    report::{OutputRecord, ResourceReport},
};
use sirius_asset_core::pattern::testing::compilations;
use sirius_asset_files::digest::sha256;

const BUNDLE: &[u8] = b"synthetic bundle";

/// What an export with the settings `raw` records about the bundle `source`.
fn copied(raw: &Config, source: &str) -> ResourceReport {
    ResourceReport {
        source: source.into(),
        source_sha256: sha256(BUNDLE),
        outputs: vec![OutputRecord {
            path: raw.output_path(source).unwrap(),
            kind: KIND.into(),
            bytes: BUNDLE.len() as u64,
            sha256: sha256(BUNDLE),
            object: None,
        }],
        ..Default::default()
    }
}

/// An export with these records and their files.
fn export(raw: &Config, resources: Vec<ResourceReport>) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let mut journal = String::new();
    for (index, mut resource) in resources.iter().cloned().enumerate() {
        resource.output_directory = format!("{index:05}");
        for output in &resource.outputs {
            let path = root.path().join(&resource.output_directory);
            let path = path.join(&output.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, BUNDLE).unwrap();
        }
        journal += &(sonic_rs::to_string(&resource).unwrap() + "\n");
    }
    std::fs::write(root.path().join("resources.jsonl"), journal).unwrap();
    let count = resources.len();
    let summary = ExportSummary {
        raw_bundles: Some(raw.clone()),
        schema_version: 4,
        region: Region::Jp,
        platform: "iOS".into(),
        complete: true,
        retained: true,
        input_files: count,
        catalog_files: count,
        catalog_sha256: "b".repeat(64),
        succeeded: count,
        output_files: count,
        output_bytes: (count * BUNDLE.len()) as u64,
        payloads: [(KIND.into(), count)].into(),
        ..Default::default()
    };
    let summary = sonic_rs::to_vec(&summary).unwrap();
    std::fs::write(root.path().join("summary.json"), summary).unwrap();
    root
}

#[tokio::test]
async fn patterns_are_compiled_once_however_many_bundles_there_are() {
    for count in [1, 30] {
        let raw = Config {
            include: vec![format!("^verified-{count}/")],
            exclude: vec![format!("^verified-{count}/debug")],
            ..Default::default()
        };
        let resources = (0..count).map(|i| copied(&raw, &format!("verified-{count}/{i}.bundle")));
        let root = export(&raw, resources.collect());
        let report = verify(root.path(), Region::Jp).await.unwrap();
        assert_eq!(report.files_verified, count);
        for pattern in raw.include.iter().chain(&raw.exclude) {
            assert_eq!(compilations(pattern), 1, "{pattern}");
        }
    }
}

#[tokio::test]
async fn a_summary_with_unusable_settings_is_rejected() {
    let raw = Config::default();
    let resources = || vec![copied(&raw, "a.bundle")];
    assert!(verify(export(&raw, resources()).path(), Region::Jp)
        .await
        .is_ok());
    for yaml in ["include: ['(']", "exclude: ['']", "output_prefix: ../raw"] {
        let broken: Config = yaml_serde::from_str(yaml).unwrap();
        let result = verify(export(&broken, resources()).path(), Region::Jp).await;
        assert!(matches!(result, Err(Error::Verification)), "{yaml}");
    }
}

#[tokio::test]
async fn dependencies_are_verified_beside_selected_bundles_but_other_copies_are_not() {
    let raw = Config {
        include: vec!["^scene".into()],
        include_dependencies: true,
        ..Default::default()
    };
    let resources = |reason| {
        let mut scene = copied(&raw, "scene.bundle");
        scene.raw_bundle = Some(Reason::Selected);
        let mut atlas = copied(&raw, "atlas.bundle");
        atlas.raw_bundle = reason;
        vec![scene, atlas]
    };
    let complete = export(&raw, resources(Some(Reason::Dependency)));
    let report = verify(complete.path(), Region::Jp).await.unwrap();
    assert_eq!(report.files_verified, 2);
    for reason in [None, Some(Reason::Selected)] {
        let unrelated = export(&raw, resources(reason));
        let result = verify(unrelated.path(), Region::Jp).await;
        assert!(matches!(result, Err(Error::Verification)), "{reason:?}");
    }
    // The same records do not fit settings that select by pattern only.
    let patterns = Config {
        include_dependencies: false,
        ..raw.clone()
    };
    for reason in [None, Some(Reason::Dependency)] {
        let root = export(&patterns, resources(reason));
        assert!(verify(root.path(), Region::Jp).await.is_err());
    }
}
