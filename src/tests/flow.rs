//! Complete runs across the layers: download, offline verification and raw export.
use super::download::upstream::Upstream;
use sirius_asset_catalog::{verify, CatalogLayout, Receipt};
use sirius_asset_core::region::Region;
use sirius_asset_testkit::{
    catalog::{catalog_fixture, global_catalog, UNITY_PROVIDER},
    fixtures,
    snapshot::GLOBAL_HASH,
};

#[tokio::test]
async fn global_bundle_names_with_path_punctuation_download_verify_and_export() {
    // Global 1.1.0 ships a stamp bundle whose name joins character names with `&`; Global 1.3.0
    // ships sounds with a space in the name. The CDN fixture sees the decoded path.
    let name = "stamp_rare_uika&mutsumi+umiri,nyamu=sakiko@001~x! _fd778d59.bundle";
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Hk).await;
    upstream.config.output = root.path().join("downloads");
    upstream.enable_assets(true);
    upstream.put_catalog(catalog_fixture(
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
    ));
    upstream.cdn.put(name, "UnityFS\0stamp");
    upstream.cdn.put("plain.bundle", "UnityFS\0plain");
    let path = upstream.client().fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("assets").join(name)).unwrap(),
        b"UnityFS\0stamp"
    );
    assert_eq!(upstream.downloads(name), 1);
    let report = verify::verify(&path).await.unwrap();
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
    sirius_asset_journal::verify::verify(&output, Region::Hk)
        .await
        .unwrap();
}

#[tokio::test]
async fn global_download_verify_and_export_are_anonymous_on_the_global_layout() {
    for region in [Region::Hk, Region::En, Region::Kr] {
        let root = tempfile::tempdir().unwrap();
        let mut upstream = Upstream::start(region).await;
        upstream.config.output = root.path().join("downloads");
        upstream.enable_assets(true);
        upstream.put_catalog(global_catalog());
        upstream.cdn.put("fixture.bundle", fixtures::BUNDLE_PREFIX);
        upstream.cdn.put("plain.bundle", "UnityFS\0plain");
        upstream.cdn.put("sound.acb", "@UTFsynthetic");
        let path = upstream.client().fetch().await.unwrap();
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
        assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_HASH));
        assert_eq!(receipt.catalog_locale, None);
        assert_eq!(receipt.update.as_ref().unwrap().assets.len(), 3);
        assert_eq!(
            upstream.cdn.requested(),
            [
                "catalog_1.0.0.104.hash",
                "catalog_1.0.0.104.bin",
                "fixture.bundle",
                "plain.bundle",
                "sound.acb",
                "catalog_1.0.0.104.hash"
            ]
        );
        upstream.check_scopes();
        let text = std::fs::read_to_string(path.join("receipt.json")).unwrap();
        assert!(!text.contains("internal-fixture") && !text.contains("dummy.net"));
        // Offline verification uses the stored bundle base, not string stripping.
        let report = verify::verify(&path).await.unwrap();
        assert_eq!(report.region, region);
        assert_eq!(report.asset_files_verified, 3);
        assert_eq!(report.decrypted_bundles, 1);
        assert_eq!(report.platform_hash, GLOBAL_HASH);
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
        assert!(sirius_asset_journal::verify::verify(&output, Region::Jp)
            .await
            .is_err());
        // A tampered bundle base (or a JP-style reinterpretation) fails verification.
        for tamper in 0..3 {
            let mut value: Receipt = sonic_rs::from_str(&text).unwrap();
            match tamper {
                0 => value.bundle_base_url = Some("https://evil.example/asset/Android".into()),
                1 => value.bundle_base_url = None,
                _ => value.catalog_layout = None,
            }
            std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
            assert!(verify::verify(&path).await.is_err(), "{tamper}");
        }
        std::fs::write(path.join("receipt.json"), &text).unwrap();
        assert!(verify::verify(&path).await.is_ok());
    }
}
