//! Snapshot, catalog and receipt: what is published, and what never is.
use super::upstream::{enable_assets, serve};
use crate::{region, tests::config, Error};
use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use sirius_asset_catalog::{verify, Receipt, SnapshotResponse};
use sirius_asset_testkit::{
    catalog::{catalog, labeled_catalog, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    publication,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// All files of a publication. Origin, credential name and times differ in every run and are
/// blanked in the receipt.
fn contents(directory: &Path) -> (BTreeMap<PathBuf, Vec<u8>>, sonic_rs::Value) {
    let mut files = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(directory).unwrap().to_path_buf();
                files.insert(name, std::fs::read(path).unwrap());
            }
        }
    }
    let text = files.remove(Path::new("receipt.json")).unwrap();
    let receipt: Receipt = sonic_rs::from_slice(&text).unwrap();
    let text = String::from_utf8(text)
        .unwrap()
        .replace(&receipt.snapshot.effective_cdn_root, "origin")
        .replace(&receipt.snapshot.credential_ref, "credential")
        .replace(
            &sonic_rs::to_string(&receipt.snapshot.observed_at).unwrap(),
            "0",
        )
        .replace(&sonic_rs::to_string(&receipt.downloaded_at).unwrap(), "0");
    (files, sonic_rs::from_str(&text).unwrap())
}

/// Other layers start from the `publication` of the testkit instead of this client, so the two must
/// agree on every file and every receipt field.
#[tokio::test]
async fn generated_publications_equal_the_ones_this_client_writes() {
    let resources: [publication::Resource; 3] = [
        ("sound/voice.acb", CRI_PROVIDER, b"@UTFfixture"),
        ("plain.bundle", UNITY_PROVIDER, b"UnityFS\0plain"),
        ("builtin.bundle", CRYPT_PROVIDER, b"UnityFS\0builtin"),
    ];
    for complete in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        let generated = if complete {
            enable_assets(&mut cfg, false);
            publication::complete(dir.path(), &resources)
        } else {
            publication::catalog_only(dir.path(), &catalog())
        };
        let bytes = std::fs::read(generated.join("catalog_main.bin")).unwrap();
        let (client, fixture, server) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
        for (path, _, bytes) in resources {
            let response = (StatusCode::OK, bytes.to_vec());
            fixture.assets.lock().unwrap().insert(path.into(), response);
        }
        let downloaded = client.fetch().await.unwrap();
        assert_eq!(contents(&generated), contents(&downloaded));
        let report = verify::verify(&generated).await.unwrap();
        assert_eq!(report.full_catalog, complete);
        assert_eq!(report.asset_files_verified, if complete { 3 } else { 0 });
        server.abort();
    }
}

#[tokio::test]
async fn complete_flow_pins_version_isolates_auth_and_publishes_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, fixture, task) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let path = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("catalog_main.bin")).unwrap(),
        catalog()
    );
    let receipt = std::fs::read_to_string(path.join("receipt.json")).unwrap();
    let value: Receipt = sonic_rs::from_str(&receipt).unwrap();
    assert_eq!(value.sha256, hex::encode(Sha256::digest(catalog())));
    assert_eq!(value.snapshot.resource_version, "r1");
    assert!(!receipt.contains("cdn-fixture"));
    assert!(!receipt.contains("internal-fixture"));
    let seen = fixture.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].1, "Bearer internal-fixture");
    assert!(seen[1].1.starts_with("Basic "));
    assert!(!seen[1].1.contains("internal-fixture"));
    task.abort();
}

#[tokio::test]
async fn stale_snapshot_fails_before_cdn_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, fixture, task) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let mut snapshot: SnapshotResponse =
        sonic_rs::from_str(&fixture.snapshot.lock().unwrap()).unwrap();
    snapshot.stale = true;
    *fixture.snapshot.lock().unwrap() = sonic_rs::to_string(&snapshot).unwrap();
    assert!(matches!(client.fetch().await, Err(Error::Snapshot)));
    assert_eq!(fixture.seen.lock().unwrap().len(), 1);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    task.abort();
}

#[tokio::test]
async fn redirect_error_and_invalid_content_never_publish_or_replace_previous_output() {
    for (status, data) in [
        (StatusCode::FOUND, catalog()),
        (StatusCode::FORBIDDEN, catalog()),
        (StatusCode::OK, b"<html>error</html>".to_vec()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("previous"), "keep").unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        let (client, fixture, task) = serve(cfg, status, data, Duration::ZERO).await;
        assert!(client.fetch().await.is_err());
        assert_eq!(fixture.seen.lock().unwrap().len(), 2);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("previous")).unwrap(),
            "keep"
        );
        task.abort();
    }
}

#[tokio::test]
async fn canceled_download_does_not_publish() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, fixture, server) =
        serve(cfg, StatusCode::OK, catalog(), Duration::from_secs(60)).await;
    let job = tokio::spawn(async move { client.fetch().await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.seen.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    job.abort();
    let _ = job.await;
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    server.abort();
}

#[tokio::test]
#[ignore = "requires SIRIUS_CATALOG_SAMPLE pointing to a local binary catalog"]
async fn real_catalog_fixture_is_preserved_byte_for_byte() {
    let bytes =
        std::fs::read(std::env::var("SIRIUS_CATALOG_SAMPLE").expect("set SIRIUS_CATALOG_SAMPLE"))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, _, task) = serve(cfg, StatusCode::OK, bytes.clone(), Duration::ZERO).await;
    let output = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(output.join("catalog_main.bin")).unwrap(),
        bytes
    );
    task.abort();
}

#[tokio::test]
async fn catalog_only_publication_is_structurally_valid_and_offline_verifiable() {
    for good in [false, true] {
        let output = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = output.path().into();
        let bytes = if good {
            catalog()
        } else {
            vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 1, 2, 3, 4]
        };
        let (client, _, server) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
        let result = client.fetch().await;
        if good {
            let report = sirius_asset_catalog::verify::verify(&result.unwrap())
                .await
                .unwrap();
            assert_eq!(report.asset_files_verified, 0);
            assert_eq!(report.planned_remote_files, 1);
        } else {
            assert!(matches!(result, Err(Error::Catalog)));
            assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
        }
        server.abort();
    }
}

#[tokio::test]
async fn catalog_retries_transient_status_only_and_cleans_staging() {
    for (status, attempts) in [
        (StatusCode::TOO_MANY_REQUESTS, 3),
        (StatusCode::SERVICE_UNAVAILABLE, 3),
        (StatusCode::FORBIDDEN, 1),
        (StatusCode::PARTIAL_CONTENT, 1),
    ] {
        let output = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = output.path().into();
        let (client, f, server) = serve(cfg, status, catalog(), Duration::ZERO).await;
        assert!(matches!(client.fetch().await, Err(Error::Status(_))));
        assert_eq!(
            f.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|(p, _)| p == "catalog")
                .count(),
            attempts
        );
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
        server.abort();
    }
}

#[tokio::test]
async fn wrong_region_never_reaches_cdn_even_when_url_and_credentials_match() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, f, server) = serve(cfg, StatusCode::OK, vec![], Duration::ZERO).await;
    let mut s: SnapshotResponse = sonic_rs::from_str(&f.snapshot.lock().unwrap()).unwrap();
    s.snapshot.schema_version = 2;
    s.snapshot.region = Some(region::Region::Kr);
    *f.snapshot.lock().unwrap() = sonic_rs::to_string(&s).unwrap();
    assert!(matches!(client.fetch().await, Err(Error::Snapshot)));
    assert!(f.seen.lock().unwrap().iter().all(|(p, _)| p == "snapshot"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    server.abort();
}

#[tokio::test]
async fn selected_download_receipt_verifies_exact_subset_without_claiming_full_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    enable_assets(&mut cfg, false);
    cfg.assets.as_mut().unwrap().selection.keys = vec!["InitialDownload".into()];
    let (client, fixture, task) =
        serve(cfg, StatusCode::OK, labeled_catalog(), Duration::ZERO).await;
    fixture.assets.lock().unwrap().extend([
        (
            "root.bundle".into(),
            (StatusCode::OK, b"UnityFS\0root".to_vec()),
        ),
        (
            "shared.bundle".into(),
            (StatusCode::OK, b"UnityFS\0shared".to_vec()),
        ),
    ]);
    let output = client.fetch().await.unwrap();
    let checked = verify::verify(&output).await.unwrap();
    assert_eq!(checked.asset_files_verified, 2);
    assert_eq!(checked.catalog_remote_files, 3);
    assert!(!checked.full_catalog);
    assert!(!output.join("assets/other.bundle").exists());
    let receipt_path = output.join("receipt.json");
    let mut receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
    receipt.update.as_mut().unwrap().selection.keys.clear();
    std::fs::write(receipt_path, sonic_rs::to_vec(&receipt).unwrap()).unwrap();
    assert!(
        verify::verify(&output).await.is_err(),
        "a subset cannot be relabeled as a complete publication"
    );
    task.abort();
}
