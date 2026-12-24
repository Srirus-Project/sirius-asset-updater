//! Snapshot, catalog and receipt: what is published, and what never is.
use super::{
    files,
    upstream::{Upstream, BASIC, INTERNAL},
};
use sha2::{Digest, Sha256};
use sirius_asset_catalog::{verify, Receipt};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{
    catalog::{catalog, labeled_catalog, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    publication,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// JP servers with this catalog and a client that writes to `output`.
async fn serve(output: &Path, catalog: Vec<u8>) -> Upstream {
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.into();
    upstream.put_catalog(catalog);
    upstream
}

/// All files of a publication. Origin, credential name and times differ in every run and are
/// blanked in the receipt.
fn contents(directory: &Path) -> (BTreeMap<PathBuf, Vec<u8>>, sonic_rs::Value) {
    let mut files = files(directory);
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
        let generated = if complete {
            publication::complete(dir.path(), &resources)
        } else {
            publication::catalog_only(dir.path(), &catalog())
        };
        let bytes = std::fs::read(generated.join("catalog_main.bin")).unwrap();
        let mut upstream = serve(dir.path(), bytes).await;
        if complete {
            upstream.enable_assets(false);
        }
        for (path, _, bytes) in resources {
            upstream.cdn.put(path, bytes);
        }
        let downloaded = upstream.client().fetch().await.unwrap();
        assert_eq!(contents(&generated), contents(&downloaded));
        let report = verify::verify(&generated).await.unwrap();
        assert_eq!(report.full_catalog, complete);
        assert_eq!(report.asset_files_verified, if complete { 3 } else { 0 });
    }
}

#[tokio::test]
async fn complete_flow_pins_version_isolates_auth_and_publishes_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = serve(dir.path(), catalog()).await;
    let path = upstream.client().fetch().await.unwrap();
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
    let ([snapshot], [catalog]) = (&upstream.api.requests()[..], &upstream.cdn.requests()[..])
    else {
        panic!("expected one request for the snapshot and one for the catalog");
    };
    assert_eq!(snapshot.header("authorization"), Some(INTERNAL));
    assert_eq!(catalog.header("authorization"), Some(BASIC));
}

#[tokio::test]
async fn stale_snapshot_fails_before_cdn_request() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = serve(dir.path(), catalog()).await;
    upstream.api.expire();
    // Old and marked as stale; the catalog crate tests each of the two alone.
    let result = upstream.client().fetch().await;
    assert!(matches!(result, Err(Error::Snapshot)));
    assert_eq!(upstream.api_calls(), ["snapshot"]);
    assert!(upstream.cdn.requests().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn redirect_error_and_invalid_content_never_publish_or_replace_previous_output() {
    for (status, data) in [
        (302, catalog()),
        (403, catalog()),
        (200, b"<html>error</html>".to_vec()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("previous"), "keep").unwrap();
        let upstream = serve(dir.path(), Vec::new()).await;
        upstream.cdn.answer("catalog_main.bin", status, data);
        assert!(upstream.client().fetch().await.is_err());
        assert_eq!(upstream.api_calls(), ["snapshot"]);
        assert_eq!(upstream.cdn.requested(), ["catalog_main.bin"]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("previous")).unwrap(),
            "keep"
        );
    }
}

#[tokio::test]
async fn canceled_download_does_not_publish() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = serve(dir.path(), catalog()).await;
    let delay = Duration::from_secs(60);
    upstream.cdn.delay("catalog_main.bin", delay);
    let client = upstream.client();
    let job = tokio::spawn(async move { client.fetch().await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while upstream.cdn.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    job.abort();
    let _ = job.await;
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
#[ignore = "requires SIRIUS_CATALOG_SAMPLE pointing to a local binary catalog"]
async fn real_catalog_fixture_is_preserved_byte_for_byte() {
    let bytes =
        std::fs::read(std::env::var("SIRIUS_CATALOG_SAMPLE").expect("set SIRIUS_CATALOG_SAMPLE"))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let upstream = serve(dir.path(), bytes.clone()).await;
    let output = upstream.client().fetch().await.unwrap();
    assert_eq!(
        std::fs::read(output.join("catalog_main.bin")).unwrap(),
        bytes
    );
}

#[tokio::test]
async fn catalog_only_publication_is_structurally_valid_and_offline_verifiable() {
    for good in [false, true] {
        let output = tempfile::tempdir().unwrap();
        let bytes = if good {
            catalog()
        } else {
            vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 1, 2, 3, 4]
        };
        let upstream = serve(output.path(), bytes).await;
        let result = upstream.client().fetch().await;
        if good {
            let report = verify::verify(&result.unwrap()).await.unwrap();
            assert_eq!(report.asset_files_verified, 0);
            assert_eq!(report.planned_remote_files, 1);
        } else {
            assert!(matches!(result, Err(Error::Catalog)));
            assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
        }
    }
}

#[tokio::test]
async fn catalog_retries_transient_status_only_and_cleans_staging() {
    for (status, attempts) in [(429, 3), (503, 3), (403, 1), (206, 1)] {
        let output = tempfile::tempdir().unwrap();
        let upstream = serve(output.path(), Vec::new()).await;
        upstream.cdn.answer("catalog_main.bin", status, catalog());
        let result = upstream.client().fetch().await;
        assert!(matches!(result, Err(Error::Status(code)) if code == status));
        assert_eq!(upstream.downloads("catalog_main.bin"), attempts);
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn wrong_region_never_reaches_cdn_even_when_url_and_credentials_match() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = serve(dir.path(), Vec::new()).await;
    upstream.api.update(|snapshot| {
        assert_eq!(snapshot.schema_version, 2);
        snapshot.region = "kr".into();
    });
    let result = upstream.client().fetch().await;
    assert!(matches!(result, Err(Error::Snapshot)));
    assert_eq!(upstream.api_calls(), ["snapshot"]);
    assert!(upstream.cdn.requests().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn selected_download_receipt_verifies_exact_subset_without_claiming_full_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let mut upstream = serve(dir.path(), labeled_catalog()).await;
    upstream.enable_assets(false).selection.keys = vec!["InitialDownload".into()];
    upstream.cdn.put("root.bundle", "UnityFS\0root");
    upstream.cdn.put("shared.bundle", "UnityFS\0shared");
    let output = upstream.client().fetch().await.unwrap();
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
}
