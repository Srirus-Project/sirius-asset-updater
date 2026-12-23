use super::*;
use crate::export::ExportSummary;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("00000")).unwrap();
    std::fs::write(root.path().join("00000/payload.bin"), b"synthetic export").unwrap();
    let report = sonic_rs::json!({
        "source":"synthetic.bundle", "source_sha256":"a".repeat(64), "output_directory":"00000",
        "objects":1, "selected_objects":1, "skipped_objects":0, "errors":[],
        "outputs":[{"path":"payload.bin", "kind":"binary", "bytes":16,
                    "sha256":hex::encode(Sha256::digest(b"synthetic export"))}]
    });
    // This synthetic payload is 16 bytes; no game data is used.
    let mut report = sonic_rs::to_vec(&report).unwrap();
    report.push(b'\n');
    std::fs::write(root.path().join("resources.jsonl"), report).unwrap();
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
    std::fs::write(
        root.path().join("summary.json"),
        sonic_rs::to_vec(&summary).unwrap(),
    )
    .unwrap();
    root
}
#[tokio::test]
async fn verification_progress_counts_only_verified_payloads_and_never_masks_failure() {
    let root = fixture();
    let (tx, rx) = tokio::sync::watch::channel(VerificationProgress::default());
    let report = verify_with_progress(root.path(), Region::Jp, 0, tx)
        .await
        .unwrap();
    assert_eq!(rx.borrow().files, report.files_verified);
    assert_eq!(rx.borrow().bytes, report.bytes_verified);
    std::fs::write(root.path().join("00000/payload.bin"), b"corrupted export").unwrap();
    let (tx, rx) = tokio::sync::watch::channel(VerificationProgress::default());
    assert!(verify_with_progress(root.path(), Region::Jp, 0, tx)
        .await
        .is_err());
    assert_eq!(rx.borrow().files, 0);
    assert_eq!(rx.borrow().bytes, 0);
}
#[tokio::test]
async fn complete_inventory_and_scope_are_verified() {
    let root = fixture();
    let verified = prepare(root.path(), Region::Jp).await.unwrap();
    assert_eq!(verified.report.files_verified, 1);
    assert_eq!(verified.report.bytes_verified, 16);
    let inventory = std::fs::read_to_string(verified.inventory.path()).unwrap();
    assert_eq!(inventory.lines().count(), 3);
    assert!(inventory.contains("00000/payload.bin"));
    assert!(verify(root.path(), Region::Hk).await.is_err());
    assert!(verify(root.path(), Region::Cn).await.is_err());
    let path = root.path().join("summary.json");
    let mut summary: ExportSummary = sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    summary.full_catalog = false;
    summary.full_export = false;
    summary.catalog_files = 2;
    std::fs::write(path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    let report = verify(root.path(), Region::Jp).await.unwrap();
    assert!(!report.full_catalog && !report.full_export);
}
#[tokio::test]
async fn representation_override_cannot_claim_full_native_export() {
    let root = fixture();
    let path = root.path().join("summary.json");
    let mut summary: ExportSummary = sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    summary.read_kinds = yaml_serde::from_str("default: object_raw").unwrap();
    std::fs::write(&path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    assert!(verify(root.path(), Region::Jp).await.is_err());
    summary.full_export = false;
    std::fs::write(&path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    assert!(!verify(root.path(), Region::Jp).await.unwrap().full_export);
    summary
        .read_kinds
        .classes
        .insert(28, crate::read_policy::Kind::Font);
    std::fs::write(&path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    assert!(verify(root.path(), Region::Jp).await.is_err());
}
#[tokio::test]
async fn corruption_missing_extra_files_and_incomplete_receipts_are_rejected() {
    for mutation in 0..8 {
        let root = fixture();
        match mutation {
            0 => {
                std::fs::write(root.path().join("00000/payload.bin"), b"corrupt contents").unwrap()
            }
            1 => std::fs::remove_file(root.path().join("00000/payload.bin")).unwrap(),
            2 => std::fs::write(root.path().join("00000/unlisted"), b"extra").unwrap(),
            3 => std::fs::write(root.path().join("unlisted"), b"extra").unwrap(),
            4 => {
                let path = root.path().join("resources.jsonl");
                let mut bytes = std::fs::read(&path).unwrap();
                bytes.extend(bytes.clone());
                std::fs::write(path, bytes).unwrap();
            }
            _ => {
                let path = root.path().join("summary.json");
                let mut summary: ExportSummary =
                    sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                match mutation {
                    5 => summary.complete = false,
                    6 => summary.retained = false,
                    _ => summary.output_bytes += 1,
                }
                std::fs::write(path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
            }
        }
        assert!(
            verify(root.path(), Region::Jp).await.is_err(),
            "mutation {mutation}"
        );
    }
}
#[tokio::test]
async fn unsafe_paths_and_oversized_reports_are_rejected() {
    for path in [
        "../outside",
        "/absolute",
        "nested/../../outside",
        "C:/outside",
        "x\\outside",
        "./payload.bin",
        "x//y",
    ] {
        let root = fixture();
        let journal = root.path().join("resources.jsonl");
        let text = std::fs::read_to_string(&journal)
            .unwrap()
            .replace("payload.bin", &path.replace('\\', "\\\\"));
        std::fs::write(journal, text).unwrap();
        assert!(verify(root.path(), Region::Jp).await.is_err());
    }
    let root = fixture();
    std::fs::write(
        root.path().join("resources.jsonl"),
        vec![b' '; journal::MAX_REPORT as usize + 1],
    )
    .unwrap();
    assert!(verify(root.path(), Region::Jp).await.is_err());
}
#[cfg(unix)]
#[tokio::test]
async fn file_and_directory_links_are_rejected_without_following_them() {
    let root = fixture();
    let external = tempfile::tempdir().unwrap();
    std::fs::write(external.path().join("payload.bin"), b"synthetic export").unwrap();
    std::fs::remove_file(root.path().join("00000/payload.bin")).unwrap();
    std::os::unix::fs::symlink(
        external.path().join("payload.bin"),
        root.path().join("00000/payload.bin"),
    )
    .unwrap();
    assert!(verify(root.path(), Region::Jp).await.is_err());
    std::fs::remove_dir_all(root.path().join("00000")).unwrap();
    std::os::unix::fs::symlink(external.path(), root.path().join("00000")).unwrap();
    assert!(verify(root.path(), Region::Jp).await.is_err());
}
