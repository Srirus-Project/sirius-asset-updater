//! Receipts of every published format, and the bundle directory they are planned against.
use super::Receipt;
use crate::{CatalogLayout, Selection};
use chrono::Utc;
use sirius_asset_core::region::Region;
use sirius_asset_testkit::snapshot::Snapshot;

macro_rules! golden {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/golden/",
            $name
        ))
    };
}

#[test]
fn receipts_written_before_explicit_bundle_bases_still_verify_as_jp() {
    // A 1.2.0 JP receipt: no layout, no bundle base; the base comes from the catalog URL.
    let old = format!(
        r#"{{"snapshot":{},"catalog_url":"https://static.example/asset/r1/iOS/h1/catalog_main.bin","bytes":1,"sha256":"{}","downloaded_at":"{}"}}"#,
        sonic_rs::to_string(&Snapshot::jp("https://static.example")).unwrap(),
        "a".repeat(64),
        Utc::now().to_rfc3339()
    );
    let receipt: Receipt = sonic_rs::from_str(&old).unwrap();
    assert_eq!(
        receipt.remote().unwrap(),
        ("https://static.example/asset/r1/iOS/h1".to_string(), None)
    );
    // New JP receipts store the same base explicitly and it must agree.
    let mut explicit: Receipt = sonic_rs::from_str(&old).unwrap();
    explicit.catalog_layout = Some(CatalogLayout::Jp);
    explicit.bundle_base_url = Some("https://static.example/asset/r1/iOS/h1".into());
    assert!(explicit.remote().is_ok());
    explicit.bundle_base_url = Some("https://static.example/asset/r2/iOS/h1".into());
    assert!(explicit.remote().is_err());
    explicit.bundle_base_url = None;
    explicit.catalog_locale = Some("en".into());
    assert!(explicit.remote().is_err());
    // A Global receipt without its explicit base is never guessed.
    let mut global: Receipt = sonic_rs::from_str(&old).unwrap();
    global.catalog_layout = Some(CatalogLayout::Global);
    assert!(global.remote().is_err());
}

#[test]
fn receipts_of_every_format_load_and_are_written_as_they_came() {
    const HASH: &str = "0123456789abcdef0123456789abcdef";
    let jp = format!("https://static.example/asset/5.0.0/iOS/{HASH}");
    let hk = format!("https://static.example/asset/5.0.0/Android/{HASH}");
    for (text, schema, region, base) in [
        (
            golden!("receipts/schema1-catalog-only.json"),
            1,
            Region::Jp,
            &jp,
        ),
        (golden!("receipts/schema2-tw.json"), 2, Region::Hk, &hk),
        (golden!("download/receipt.json"), 2, Region::Jp, &jp),
    ] {
        let receipt: Receipt = sonic_rs::from_str(text).unwrap();
        assert_eq!(receipt.snapshot.schema_version, schema);
        assert_eq!(receipt.snapshot.region_identity().unwrap(), region);
        assert_eq!(receipt.remote().unwrap(), (base.clone(), None));
        assert_eq!(receipt.update.is_some(), schema == 2);
        // Only the deprecated name of the hk region is not written back.
        let written = sonic_rs::to_string_pretty(&receipt).unwrap();
        assert_eq!(written, text.trim_end().replace(r#""tw""#, r#""hk""#));
    }
    // Schema 3 with everything a Global download records.
    let text = r#"{"snapshot":{"region":"kr","schema_version":3,"environment":"release","platform":"Android","client_version":"1.0.1","protocol_version":"1.0.1","master_version":"m1","resource_version":"r1","platform_hash":"0123456789abcdef0123456789abcdef","effective_cdn_root":"https://static.example","credential_ref":"","observed_at":"2020-01-02T03:04:05Z","source":"remote","catalog_layout":"global","catalog_url":"https://static.example/asset/Android/catalog_r1.bin","bundle_base_url":"https://static.example/asset/Android","cdn_authorization":"none"},"catalog_url":"https://static.example/asset/Android/catalog_r1_ko.bin","bytes":1,"sha256":"00","downloaded_at":"2020-01-02T03:05:06Z","catalog_layout":"global","bundle_base_url":"https://static.example/asset/Android","catalog_locale":"ko","catalog_hash":"fedcba9876543210fedcba9876543210","update":{"selection":{"keys":["Everything"],"include":["bundle$"],"exclude":["^a"],"priority":["^b"]},"cache_hits":1,"assets":[{"relative_path":"b.bundle","provider":"encrypted_bundle","bytes":9,"downloaded_sha256":"01","stored_sha256":"02","decrypted":true}],"embedded_locations":2,"logical_locations":3,"total_bytes":9}}"#;
    let receipt: Receipt = sonic_rs::from_str(text).unwrap();
    assert_eq!(receipt.snapshot.region_identity().unwrap(), Region::Kr);
    assert_eq!(
        receipt.remote().unwrap(),
        (
            "https://static.example/asset/Android".into(),
            Some("https://dummy.net/asset/Android".into())
        )
    );
    assert_eq!(sonic_rs::to_string(&receipt).unwrap(), text);
}

#[test]
fn receipts_allow_the_fields_other_versions_have() {
    let update = |fields: &str| {
        let snapshot = sonic_rs::to_string(&Snapshot::jp("https://static.example")).unwrap();
        let text = format!(
            r#"{{"snapshot":{snapshot},"catalog_url":"","bytes":1,"sha256":"","downloaded_at":"2020-01-02T03:05:06Z","added":1,"update":{{{fields}"embedded_locations":0,"logical_locations":0,"total_bytes":0}}}}"#
        );
        sonic_rs::from_str::<Receipt>(&text)
            .unwrap()
            .update
            .unwrap()
    };
    // 1.0 had no selection. The count of cache hits is optional as well.
    let first = update(r#""assets":[],"#);
    assert_eq!(
        (first.selection, first.cache_hits),
        (Selection::default(), 0)
    );
    // An older program ignores what a later one adds, so that it can be installed again.
    let later = update(
        r#""added":1,"assets":[{"relative_path":"a","provider":"cri","bytes":1,"downloaded_sha256":"","stored_sha256":"","decrypted":false,"added":1}],"#,
    );
    assert_eq!(later.assets.len(), 1);
}
