//! Receipts of every published format, and the bundle directory they are planned against.
use super::Receipt;
use crate::CatalogLayout;
use chrono::Utc;
use sirius_asset_testkit::snapshot::Snapshot;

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
