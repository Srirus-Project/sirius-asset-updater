//! Complete runs across the layers: download, offline verification and raw export.
use super::{
    download::upstream::{enable_assets, serve_global},
    global_config, GLOBAL_BASE_HASH,
};
use crate::region;
use sirius_asset_catalog::{CatalogLayout, Receipt};
use sirius_asset_testkit::catalog::{catalog_fixture, global_catalog, UNITY_PROVIDER};

#[tokio::test]
async fn global_bundle_names_with_path_punctuation_download_verify_and_export() {
    // Global 1.1.0 ships a stamp bundle whose name joins character names with `&`; Global 1.3.0
    // ships sounds with a space in the name. The CDN fixture sees the decoded path.
    let name = "stamp_rare_uika&mutsumi+umiri,nyamu=sakiko@001~x! _fd778d59.bundle";
    let root = tempfile::tempdir().unwrap();
    let mut cfg = global_config(region::Region::Hk, "https://placeholder.example");
    cfg.output = root.path().join("downloads");
    enable_assets(&mut cfg, true);
    let catalog = catalog_fixture(
        &[
            (
                &format!("https://dummy.net/asset/Android/{name}"),
                UNITY_PROVIDER,
            ),
            (
                "https://dummy.net/asset/Android/plain.bundle",
                UNITY_PROVIDER,
            ),
        ],
        true,
    );
    let (client, cdn, task) = serve_global(cfg, &[("catalog_1.0.0.104.bin", catalog)]).await;
    cdn.files
        .lock()
        .unwrap()
        .insert(name.into(), b"UnityFS\0stamp".to_vec());
    let path = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("assets").join(name)).unwrap(),
        b"UnityFS\0stamp"
    );
    assert!(cdn.seen.lock().unwrap().iter().any(|(p, _)| p == name));
    let report = sirius_asset_catalog::verify::verify(&path).await.unwrap();
    assert!(report.full_catalog);
    assert_eq!(report.asset_files_verified, 2);
    let output = root.path().join("export");
    let yaml = format!(
        "input: {path:?}\noutput: {output:?}\nretain_outputs: true\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n"
    );
    let export: crate::export::ExportConfig = yaml_serde::from_str(&yaml).unwrap();
    let summary = export.run().await.unwrap();
    assert!(summary.complete);
    assert_eq!(summary.catalog_files, 2);
    sirius_asset_journal::verify::verify(&output, region::Region::Hk)
        .await
        .unwrap();
    task.abort();
}

#[tokio::test]
async fn global_download_verify_and_export_are_anonymous_on_the_global_layout() {
    for region in [region::Region::Hk, region::Region::En, region::Region::Kr] {
        let root = tempfile::tempdir().unwrap();
        let mut cfg = global_config(region, "https://placeholder.example");
        cfg.output = root.path().join("downloads");
        enable_assets(&mut cfg, true);
        let (client, cdn, task) =
            serve_global(cfg, &[("catalog_1.0.0.104.bin", global_catalog())]).await;
        let path = client.fetch().await.unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with(&format!("catalog-{}-Android-", region.name())),
            "{name}"
        );
        assert!(std::fs::read(path.join("assets/fixture.bundle"))
            .unwrap()
            .starts_with(b"UnityFS\0"));
        let receipt: Receipt =
            sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
        let base = format!("{}/asset/Android", receipt.snapshot.effective_cdn_root);
        assert_eq!(receipt.catalog_layout, Some(CatalogLayout::Global));
        assert_eq!(receipt.bundle_base_url.as_deref(), Some(base.as_str()));
        assert_eq!(receipt.catalog_url, format!("{base}/catalog_1.0.0.104.bin"));
        assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_BASE_HASH));
        assert_eq!(receipt.catalog_locale, None);
        assert_eq!(receipt.update.as_ref().unwrap().assets.len(), 3);
        {
            let seen = cdn.seen.lock().unwrap();
            assert_eq!(
                seen.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
                [
                    "catalog_1.0.0.104.hash",
                    "catalog_1.0.0.104.bin",
                    "fixture.bundle",
                    "plain.bundle",
                    "sound.acb",
                    "catalog_1.0.0.104.hash"
                ]
            );
            assert!(seen.iter().all(|(_, auth)| auth.is_none()));
        }
        let text = std::fs::read_to_string(path.join("receipt.json")).unwrap();
        assert!(!text.contains("internal-fixture") && !text.contains("dummy.net"));
        // Offline verification uses the stored bundle base, not string stripping.
        let report = sirius_asset_catalog::verify::verify(&path).await.unwrap();
        assert_eq!(report.region, region);
        assert_eq!(report.asset_files_verified, 3);
        assert_eq!(report.decrypted_bundles, 1);
        assert_eq!(report.platform_hash, GLOBAL_BASE_HASH);
        // Raw export (no media tools) plans the same Global graph and verifies per region.
        let output = root.path().join("export");
        let yaml = format!(
            "input: {path:?}\noutput: {output:?}\nretain_outputs: true\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n"
        );
        let export: crate::export::ExportConfig = yaml_serde::from_str(&yaml).unwrap();
        let summary = export.run().await.unwrap();
        assert!(summary.complete);
        assert_eq!(summary.catalog_files, 3);
        sirius_asset_journal::verify::verify(&output, region)
            .await
            .unwrap();
        assert!(
            sirius_asset_journal::verify::verify(&output, region::Region::Jp)
                .await
                .is_err()
        );
        // A tampered bundle base (or a JP-style reinterpretation) fails verification.
        for tamper in 0..3 {
            let mut value: Receipt = sonic_rs::from_str(&text).unwrap();
            match tamper {
                0 => value.bundle_base_url = Some("https://evil.example/asset/Android".into()),
                1 => value.bundle_base_url = None,
                _ => value.catalog_layout = None,
            }
            std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
            assert!(
                sirius_asset_catalog::verify::verify(&path).await.is_err(),
                "{tamper}"
            );
        }
        std::fs::write(path.join("receipt.json"), &text).unwrap();
        assert!(sirius_asset_catalog::verify::verify(&path).await.is_ok());
        task.abort();
    }
}
