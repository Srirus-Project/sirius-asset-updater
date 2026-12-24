//! Downloads in the Global layout: localized catalogs and the pinned catalog hash. Synthetic only.
use super::upstream::{enable_assets, serve_global};
use crate::{
    region,
    tests::{global_config, GLOBAL_BASE_HASH},
    Error,
};
use sirius_asset_catalog::Receipt;
use sirius_asset_testkit::catalog::{
    catalog_fixture, global_catalog, CRI_PROVIDER, CRYPT_PROVIDER,
};

const GLOBAL_LOCALE_HASH: &str = "fedcba9876543210fedcba9876543210";

#[tokio::test]
async fn global_locale_profile_downloads_the_localized_catalog_and_pins_its_hash() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = global_config(region::Region::Kr, "https://placeholder.example");
    cfg.output = root.path().join("downloads");
    cfg.catalog_locale = Some("ko".into());
    enable_assets(&mut cfg, true);
    let localized = catalog_fixture(
        &[("https://dummy.net/asset/Android/sound.acb", CRI_PROVIDER)],
        false,
    );
    let (client, cdn, task) = serve_global(
        cfg,
        &[
            ("catalog_1.0.0.104.bin", global_catalog()),
            ("catalog_1.0.0.104_ko.bin", localized.clone()),
            (
                "catalog_1.0.0.104_ko.hash",
                GLOBAL_LOCALE_HASH.as_bytes().to_vec(),
            ),
        ],
    )
    .await;
    let path = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("catalog_main.bin")).unwrap(),
        localized
    );
    let receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt.catalog_locale.as_deref(), Some("ko"));
    assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_LOCALE_HASH));
    // The API's platform hash (base catalog) stays the job identity.
    assert_eq!(receipt.snapshot.platform_hash, GLOBAL_BASE_HASH);
    assert!(receipt
        .catalog_url
        .ends_with("/asset/Android/catalog_1.0.0.104_ko.bin"));
    assert_eq!(
        cdn.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>(),
        [
            "catalog_1.0.0.104_ko.hash",
            "catalog_1.0.0.104_ko.bin",
            "sound.acb",
            "catalog_1.0.0.104_ko.hash"
        ]
    );
    assert_eq!(
        sirius_asset_catalog::verify::verify(&path)
            .await
            .unwrap()
            .asset_files_verified,
        1
    );
    // The locale is part of the verified receipt identity.
    let mut value = receipt;
    value.catalog_locale = Some("en".into());
    std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
    assert!(sirius_asset_catalog::verify::verify(&path).await.is_err());
    task.abort();
}

#[tokio::test]
async fn global_hash_mismatch_replacement_or_foreign_hosts_never_publish() {
    for case in 0..4 {
        let root = tempfile::tempdir().unwrap();
        let mut cfg = global_config(region::Region::Hk, "https://placeholder.example");
        cfg.output = root.path().join("downloads");
        enable_assets(&mut cfg, true);
        let catalog = if case == 2 {
            catalog_fixture(
                &[(
                    "https://evil.example/asset/Android/fixture.bundle",
                    CRYPT_PROVIDER,
                )],
                false,
            )
        } else {
            global_catalog()
        };
        let (client, cdn, task) = serve_global(cfg, &[("catalog_1.0.0.104.bin", catalog)]).await;
        match case {
            // The CDN's base hash differs from the API snapshot: stop before the catalog.
            0 => {
                cdn.files.lock().unwrap().insert(
                    "catalog_1.0.0.104.hash".into(),
                    GLOBAL_LOCALE_HASH.as_bytes().to_vec(),
                );
            }
            // Same version, catalog replaced during the run: the final hash check fails.
            1 => {
                *cdn.after_catalog.lock().unwrap() = Some((
                    "catalog_1.0.0.104.hash".into(),
                    GLOBAL_LOCALE_HASH.as_bytes().to_vec(),
                ));
            }
            2 => {}
            // A malformed `.hash` body is rejected.
            _ => {
                cdn.files
                    .lock()
                    .unwrap()
                    .insert("catalog_1.0.0.104.hash".into(), b"<html>".to_vec());
            }
        }
        let result = client.fetch().await;
        match case {
            0 | 1 => assert!(matches!(result, Err(Error::Snapshot)), "{case}"),
            2 => assert!(matches!(result, Err(Error::AssetPath)), "{case}"),
            _ => assert!(matches!(result, Err(Error::Catalog)), "{case}"),
        }
        let seen: Vec<_> = cdn
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        match case {
            0 | 3 => assert_eq!(seen, ["catalog_1.0.0.104.hash"], "{case}"),
            2 => assert_eq!(
                seen,
                ["catalog_1.0.0.104.hash", "catalog_1.0.0.104.bin"],
                "{case}"
            ),
            _ => {}
        }
        let published = std::fs::read_dir(root.path().join("downloads"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(published, 0, "{case}");
        task.abort();
    }
}
