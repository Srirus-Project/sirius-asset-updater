//! The export half of the complete runs in `crates/client/src/tests/flow.rs`. It starts from the
//! downloads of the testkit, which equal those of the client.
use crate::export::ExportConfig;
use sirius_asset_catalog::verify;
use sirius_asset_core::region::Region;
use sirius_asset_journal::{summary::ExportSummary, verify as journal};
use sirius_asset_testkit::{
    catalog::{CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    publication,
};
use std::path::Path;

/// Copies the bundles of a download, which needs no media tools.
async fn export_bundles(input: &Path, output: &Path) -> ExportSummary {
    let config: ExportConfig = yaml_serde::from_str(&format!(
        "input: {input:?}\noutput: {output:?}\nretain_outputs: true\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n"
    ))
    .unwrap();
    config.run().await.unwrap()
}

#[tokio::test]
async fn global_bundle_names_with_path_punctuation_download_verify_and_export() {
    let name = "stamp_rare_uika&mutsumi+umiri,nyamu=sakiko@001~x! _fd778d59.bundle";
    let root = tempfile::tempdir().unwrap();
    let resources: [publication::Resource; 2] = [
        (name, UNITY_PROVIDER, b"UnityFS\0stamp"),
        ("plain.bundle", UNITY_PROVIDER, b"UnityFS\0plain"),
    ];
    let path = publication::complete_global(&root.path().join("downloads"), "hk", &resources);
    let report = verify::verify(&path).await.unwrap();
    assert!(report.full_catalog);
    assert_eq!(report.asset_files_verified, 2);
    let output = root.path().join("export");
    let summary = export_bundles(&path, &output).await;
    assert!(summary.complete);
    assert_eq!(summary.catalog_files, 2);
    journal::verify(&output, Region::Hk).await.unwrap();
}

#[tokio::test]
async fn global_download_verify_and_export_are_anonymous_on_the_global_layout() {
    let resources: [publication::Resource; 3] = [
        ("fixture.bundle", CRYPT_PROVIDER, b"UnityFS\0fixture"),
        ("plain.bundle", UNITY_PROVIDER, b"UnityFS\0plain"),
        ("sound.acb", CRI_PROVIDER, b"@UTFsynthetic"),
    ];
    for region in [Region::Hk, Region::En, Region::Kr] {
        let root = tempfile::tempdir().unwrap();
        let downloads = root.path().join("downloads");
        let path = publication::complete_global(&downloads, region.name(), &resources);
        let report = verify::verify(&path).await.unwrap();
        assert_eq!(report.region, region);
        assert_eq!(report.asset_files_verified, 3);
        assert_eq!(report.decrypted_bundles, 1);
        // Raw export (no media tools) plans the same Global graph and verifies per region.
        let output = root.path().join("export");
        let summary = export_bundles(&path, &output).await;
        assert!(summary.complete);
        assert_eq!(summary.catalog_files, 3);
        journal::verify(&output, region).await.unwrap();
        assert!(journal::verify(&output, Region::Jp).await.is_err());
    }
}
