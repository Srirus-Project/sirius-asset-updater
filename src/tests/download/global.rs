//! Downloads in the Global layout: localized catalogs and the pinned catalog hash. Synthetic only.
use super::upstream::Upstream;
use sirius_asset_catalog::{verify, Receipt};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{
    catalog::{catalog_fixture, global_catalog, CRI_PROVIDER, CRYPT_PROVIDER},
    fixtures,
    snapshot::GLOBAL_HASH,
};

const GLOBAL_LOCALE_HASH: &str = "fedcba9876543210fedcba9876543210";

#[tokio::test]
async fn global_locale_profile_downloads_the_localized_catalog_and_pins_its_hash() {
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Kr).await;
    upstream.config.output = root.path().join("downloads");
    upstream.config.catalog_locale = Some("ko".into());
    upstream.enable_assets(true);
    let localized = catalog_fixture(
        &[("https://dummy.net/asset/Android/sound.acb", CRI_PROVIDER)],
        false,
    );
    upstream.put_catalog(global_catalog());
    let cdn = &upstream.cdn;
    cdn.put("catalog_1.0.0.104_ko.bin", localized.clone());
    cdn.put("catalog_1.0.0.104_ko.hash", GLOBAL_LOCALE_HASH);
    cdn.put("sound.acb", "@UTFsynthetic");
    let path = upstream.client().fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("catalog_main.bin")).unwrap(),
        localized
    );
    let receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt.catalog_locale.as_deref(), Some("ko"));
    assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_LOCALE_HASH));
    // The API's platform hash (base catalog) stays the job identity.
    assert_eq!(receipt.snapshot.platform_hash, GLOBAL_HASH);
    assert!(receipt
        .catalog_url
        .ends_with("/asset/Android/catalog_1.0.0.104_ko.bin"));
    assert_eq!(
        cdn.requested(),
        [
            "catalog_1.0.0.104_ko.hash",
            "catalog_1.0.0.104_ko.bin",
            "sound.acb",
            "catalog_1.0.0.104_ko.hash"
        ]
    );
    let report = verify::verify(&path).await.unwrap();
    assert_eq!(report.asset_files_verified, 1);
    // The locale is part of the verified receipt identity.
    let mut value = receipt;
    value.catalog_locale = Some("en".into());
    std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
    assert!(verify::verify(&path).await.is_err());
}

#[tokio::test]
async fn global_hash_mismatch_replacement_or_foreign_hosts_never_publish() {
    const HASH: &str = "catalog_1.0.0.104.hash";
    const CATALOG: &str = "catalog_1.0.0.104.bin";
    for case in 0..4 {
        let root = tempfile::tempdir().unwrap();
        let mut upstream = Upstream::start(Region::Hk).await;
        upstream.config.output = root.path().join("downloads");
        upstream.enable_assets(true);
        upstream.put_catalog(if case == 2 {
            catalog_fixture(
                &[(
                    "https://evil.example/asset/Android/fixture.bundle",
                    CRYPT_PROVIDER,
                )],
                false,
            )
        } else {
            global_catalog()
        });
        let cdn = &upstream.cdn;
        cdn.put("fixture.bundle", fixtures::BUNDLE_PREFIX);
        cdn.put("plain.bundle", "UnityFS\0plain");
        cdn.put("sound.acb", "@UTFsynthetic");
        match case {
            // The CDN's base hash differs from the API snapshot: stop before the catalog.
            0 => cdn.put(HASH, GLOBAL_LOCALE_HASH),
            // Same version, catalog replaced during the run: the final hash check fails.
            1 => {
                let replaced = cdn.clone();
                cdn.on_request(CATALOG, move || replaced.put(HASH, GLOBAL_LOCALE_HASH));
            }
            2 => {}
            // A malformed `.hash` body is rejected.
            _ => cdn.put(HASH, "<html>"),
        }
        let result = upstream.client().fetch().await;
        match case {
            0 | 1 => assert!(matches!(result, Err(Error::Snapshot)), "{case}"),
            2 => assert!(matches!(result, Err(Error::AssetPath)), "{case}"),
            _ => assert!(matches!(result, Err(Error::Catalog)), "{case}"),
        }
        let seen = cdn.requested();
        match case {
            0 | 3 => assert_eq!(seen, [HASH], "{case}"),
            2 => assert_eq!(seen, [HASH, CATALOG], "{case}"),
            _ => assert_eq!(seen.last().unwrap(), HASH, "{case}"),
        }
        let published = std::fs::read_dir(root.path().join("downloads"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(published, 0, "{case}");
    }
}
