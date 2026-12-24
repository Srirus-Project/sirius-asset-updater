//! Snapshots as a Game API sends them and as receipts keep them.
mod policy;

use super::{Snapshot, SnapshotResponse};
use sirius_asset_core::region::Region;
use sirius_asset_testkit::snapshot;

#[test]
fn persisted_identity_accepts_legacy_jp_and_rejects_ambiguous_or_reserved_regions() {
    let text = sonic_rs::to_string(&snapshot::Snapshot::jp("https://static.example")).unwrap();
    let mut s: Snapshot = sonic_rs::from_str(&text).unwrap();
    assert_eq!(s.region_identity().unwrap(), Region::Jp);
    // Legacy regionless schema 1: JP iOS 1.0.3 only.
    s.schema_version = 1;
    s.region = None;
    assert!(s.region_identity().is_err());
    s.protocol_version = "1.0.3".into();
    assert_eq!(s.region_identity().unwrap(), Region::Jp);
    s.schema_version = 2;
    assert!(s.region_identity().is_err());
    s.region = Some(Region::Cn);
    assert!(s.region_identity().is_err());
    s.region = Some(Region::Kr);
    s.platform = "Android".into();
    assert_eq!(s.region_identity().unwrap(), Region::Kr);
    s.schema_version = 1;
    assert!(s.region_identity().is_err());
}

#[test]
fn snapshots_of_every_schema_load_and_are_written_as_they_came() {
    let schemas = [
        (
            r#"{"snapshot":{"schema_version":1,"environment":"release","platform":"iOS","client_version":"1.0.3","protocol_version":"1.0.3","master_version":null,"resource_version":"r1","platform_hash":"h1","effective_cdn_root":"https://static.example","credential_ref":"PASSWORD","observed_at":"2020-01-02T03:04:05Z","source":"remote"},"stale":false}"#,
            Region::Jp,
        ),
        (
            r#"{"snapshot":{"region":"jp","schema_version":2,"environment":"release","platform":"iOS","client_version":"1.0.4","protocol_version":"1.0.4","master_version":"m1","resource_version":"r1","platform_hash":"h1","effective_cdn_root":"https://static.example","credential_ref":"PASSWORD","observed_at":"2020-01-02T03:04:05Z","source":"remote"},"stale":false}"#,
            Region::Jp,
        ),
        (
            r#"{"snapshot":{"region":"kr","schema_version":3,"environment":"release","platform":"Android","client_version":"1.0.1","protocol_version":"1.0.1","master_version":"m1","resource_version":"r1","platform_hash":"0123456789abcdef0123456789abcdef","effective_cdn_root":"https://static.example","credential_ref":"","observed_at":"2020-01-02T03:04:05Z","source":"remote","catalog_layout":"global","catalog_url":"https://static.example/asset/Android/catalog_r1.bin","bundle_base_url":"https://static.example/asset/Android","cdn_authorization":"none"},"stale":true}"#,
            Region::Kr,
        ),
    ];
    for (schema, (text, region)) in (1..).zip(schemas) {
        let response: SnapshotResponse = sonic_rs::from_str(text).unwrap();
        assert_eq!(response.snapshot.schema_version, schema);
        assert_eq!(response.snapshot.region_identity().unwrap(), region);
        assert_eq!(sonic_rs::to_string(&response).unwrap(), text);
        // A field this version does not know may change what the others mean.
        for unknown in [
            text.replacen('{', r#"{"added":1,"#, 1),
            text.replace(r#""snapshot":{"#, r#""snapshot":{"added":1,"#),
        ] {
            assert!(sonic_rs::from_str::<SnapshotResponse>(&unknown).is_err());
        }
    }
}
