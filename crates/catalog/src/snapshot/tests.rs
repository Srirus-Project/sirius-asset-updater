//! Snapshots as a Game API sends them and as receipts keep them.
mod policy;

use super::Snapshot;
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
