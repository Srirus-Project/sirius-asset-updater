//! The testkit writes finished exports by itself. These tests compare it with the product.
use crate::{
    report::{OutputRecord, ResourceReport},
    summary::ExportSummary,
    verify::{prepare_partial, verify},
};
use serde::Serialize;
use sirius_asset_core::region::Region;
use sirius_asset_testkit::export_tree::{self, Export, Object, Output, Resource};
use std::{collections::BTreeMap, path::Path};

fn json(value: &impl Serialize) -> String {
    sonic_rs::to_string(value).unwrap()
}

/// Every line of the journal as the product serializes it.
fn journal(directory: &Path) -> String {
    let text = std::fs::read_to_string(directory.join("resources.jsonl")).unwrap();
    text.lines()
        .map(|line| sonic_rs::from_str::<ResourceReport>(line).unwrap())
        .map(|report| json(&report) + "\n")
        .collect()
}

#[test]
fn export_fixture_is_the_tree_the_export_tests_use() {
    let fixture = export_tree::fixture();
    let read = |name: &str| std::fs::read_to_string(fixture.path().join(name)).unwrap();
    let content = "synthetic export";
    assert_eq!(read("00000/payload.bin"), content);
    let summary = ExportSummary {
        schema_version: 4,
        region: Region::Jp,
        platform: "iOS".into(),
        complete: true,
        retained: true,
        input_files: 1,
        catalog_files: 1,
        succeeded: 1,
        output_files: 1,
        output_bytes: 16,
        unity_objects: 1,
        selected_unity_objects: 1,
        catalog_sha256: "b".repeat(64),
        full_catalog: true,
        full_export: true,
        payloads: BTreeMap::from([("binary".into(), 1)]),
        ..Default::default()
    };
    assert_eq!(read("summary.json"), json(&summary));
    let report = ResourceReport {
        source: "synthetic.bundle".into(),
        source_sha256: "a".repeat(64),
        output_directory: "00000".into(),
        objects: 1,
        selected_objects: 1,
        outputs: vec![OutputRecord {
            path: "payload.bin".into(),
            kind: "binary".into(),
            bytes: 16,
            sha256: sirius_asset_files::digest::sha256(content.as_bytes()),
            object: None,
        }],
        ..Default::default()
    };
    assert_eq!(read("resources.jsonl"), json(&report) + "\n");
    // Nothing else: the two receipts and the directory of the resource with its only file.
    let entries = |path: &Path| std::fs::read_dir(path).unwrap().count();
    assert_eq!(entries(fixture.path()), 3);
    assert_eq!(entries(&fixture.path().join("00000")), 1);
}

#[tokio::test]
async fn exports_with_objects_and_failures_are_verified_and_serialized_like_the_product_does() {
    let object = |path_id| {
        Some(Object {
            source_file: "b.bundle::CAB".into(),
            path_id,
            class_id: 28,
            name: Some("back".into()),
            container: None,
        })
    };
    let mut image = Output::new("sub/0_1.png", "image_png", "pixels");
    image.object = object(1);
    let mut broken = Output::new("0_2.png", "image_png", "more");
    broken.object = object(2);
    let mut failed = Resource::new("b.bundle", vec![broken]);
    failed.errors = vec!["object 3 class 1: synthetic failure".into()];
    let export = Export {
        region: "hk".into(),
        platform: "Android".into(),
        catalog_sha256: "c".repeat(64),
        resources: vec![Resource::new("a.bundle", vec![image]), failed],
    };
    let directory = tempfile::tempdir().unwrap();
    export.write(directory.path());
    assert!(!directory.path().join("00001").exists());
    let summary = std::fs::read_to_string(directory.path().join("summary.json")).unwrap();
    let parsed: ExportSummary = sonic_rs::from_str(&summary).unwrap();
    assert_eq!(json(&parsed), summary);
    let lines = std::fs::read_to_string(directory.path().join("resources.jsonl")).unwrap();
    assert_eq!(journal(directory.path()), lines);
    assert_eq!(
        (parsed.succeeded, parsed.failed, parsed.unity_objects),
        (1, 1, 2)
    );
    assert_eq!((parsed.output_files, parsed.output_bytes), (2, 10));
    assert!(verify(directory.path(), Region::Hk).await.is_err());
    let partial = prepare_partial(directory.path(), Region::Hk, 1);
    let report = partial.await.unwrap().report;
    assert_eq!(report.failed_resources, ["b.bundle"]);
    assert_eq!((report.files_verified, report.bytes_verified), (1, 6));
}
