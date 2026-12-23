//! Snapshot policy, region identity and the URLs that receipts store.
use crate::{
    cdn_root, component, region,
    tests::{config, global_config, global_snapshot, snapshot, GLOBAL_BASE_HASH},
    CatalogLayout, CdnAuth, CdnAuthorization, Error, Receipt, CATALOG_LOCALES,
};
use chrono::Utc;
use std::collections::BTreeMap;

#[test]
fn snapshot_policy_rejects_stale_identity_paths_and_secret_substitution() {
    let cfg = config();
    let valid = snapshot();
    let now = Utc::now();
    assert_eq!(
        valid.catalog_url(&cfg, now).unwrap(),
        "https://static.example/asset/r1/iOS/h1/catalog_main.bin"
    );
    for case in 0..10 {
        let mut s = snapshot();
        s.snapshot.observed_at = now;
        match case {
            0 => s.stale = true,
            1 => s.snapshot.observed_at = now - chrono::Duration::seconds(301),
            2 => s.snapshot.observed_at = now + chrono::Duration::seconds(1),
            3 => s.snapshot.platform = "Android".into(),
            4 => s.snapshot.environment = "cbt".into(),
            5 => s.snapshot.resource_version = "../other".into(),
            6 => s.snapshot.effective_cdn_root = "https://evil.example".into(),
            7 => s.snapshot.credential_ref = "OTHER_SECRET".into(),
            // A regionless schema-1 snapshot is legacy JP 1.0.3 only.
            8 => {
                s.snapshot.schema_version = 1;
                s.snapshot.region = None;
            }
            _ => s.snapshot.source = "offline-bundled".into(),
        }
        assert!(s.catalog_url(&cfg, now).is_err(), "case {case}");
    }
    // Legacy API (schema 1, JP 1.0.3): accepted only when the profile pins 1.0.3.
    let mut legacy = snapshot();
    legacy.snapshot.schema_version = 1;
    legacy.snapshot.region = None;
    legacy.snapshot.client_version = "1.0.3".into();
    legacy.snapshot.protocol_version = "1.0.3".into();
    let mut pinned = config();
    pinned.client_version = "1.0.3".into();
    assert!(legacy.catalog_url(&pinned, now).is_err());
    pinned.protocol_version = Some("1.0.3".into());
    assert!(legacy.catalog_url(&pinned, now).is_ok());
    // The JP default protocol is 1.0.4 (API 1.3.2 and later).
    assert_eq!(cfg.protocol_version(), "1.0.4");
}

#[test]
fn dotted_versions_are_safe_but_dot_segments_are_not() {
    assert!(component("2.3.4.567"));
    for value in [".", "..", "../x", "x/y", "%2e%2e", "x?y", "x#y"] {
        assert!(!component(value));
    }
}

#[test]
fn regional_snapshots_require_explicit_identity_and_keep_cdn_prefixes() {
    let mut cfg = config();
    cfg.region = region::Region::En;
    cfg.client_version = "1.0.1".into();
    let base = "https://cdn.example/prod/en_fixture";
    cfg.cdn_roots = BTreeMap::from([(
        base.into(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: "U".into(),
            credential_env: "P".into(),
        },
    )]);
    assert!(cfg.validate().is_ok());
    let mut s = snapshot();
    s.snapshot.schema_version = 2;
    s.snapshot.region = Some(region::Region::En);
    s.snapshot.platform = "Android".into();
    s.snapshot.client_version = "1.0.1".into();
    s.snapshot.protocol_version = "1.0.1".into();
    s.snapshot.effective_cdn_root = base.into();
    s.snapshot.credential_ref = "P".into();
    // Global snapshots must state the Global layout (schema 3); schema 2 is JP layout only.
    assert!(s.catalog_url(&cfg, Utc::now()).is_err());
    s.snapshot.schema_version = 3;
    s.snapshot.platform_hash = "0123456789abcdef0123456789abcdef".into();
    s.snapshot.catalog_layout = Some(CatalogLayout::Global);
    s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    s.snapshot.catalog_url = Some(format!("{base}/asset/Android/catalog_r1.bin"));
    s.snapshot.bundle_base_url = Some(format!("{base}/asset/Android"));
    assert_eq!(
        s.catalog_url(&cfg, Utc::now()).unwrap(),
        "https://cdn.example/prod/en_fixture/asset/Android/catalog_r1.bin"
    );
    for region in [
        None,
        Some(region::Region::Jp),
        Some(region::Region::Hk),
        Some(region::Region::Kr),
        Some(region::Region::Cn),
    ] {
        let mut wrong = s.clone();
        wrong.snapshot.region = region;
        assert!(wrong.catalog_url(&cfg, Utc::now()).is_err());
    }
    s.snapshot.schema_version = 1;
    s.snapshot.region = None;
    assert!(s.catalog_url(&cfg, Utc::now()).is_err());
    cfg.region = region::Region::Cn;
    assert!(cfg.validate().is_err());
    for bad in [
        "https://cdn.example/prod/../en",
        "https://cdn.example/%2f/prod",
        "https://cdn.example/prod/en?x=1",
        "https://cdn.example/prod/en/",
    ] {
        assert!(!cdn_root(bad), "{bad}");
    }
}

#[test]
fn persisted_identity_accepts_legacy_jp_and_rejects_ambiguous_or_reserved_regions() {
    let mut s = snapshot().snapshot;
    assert_eq!(s.region_identity().unwrap(), region::Region::Jp);
    // Legacy regionless schema 1: JP iOS 1.0.3 only.
    s.schema_version = 1;
    s.region = None;
    assert!(s.region_identity().is_err());
    s.protocol_version = "1.0.3".into();
    assert_eq!(s.region_identity().unwrap(), region::Region::Jp);
    s.schema_version = 2;
    assert!(s.region_identity().is_err());
    s.region = Some(region::Region::Cn);
    assert!(s.region_identity().is_err());
    s.region = Some(region::Region::Kr);
    s.platform = "Android".into();
    assert_eq!(s.region_identity().unwrap(), region::Region::Kr);
    s.schema_version = 1;
    assert!(s.region_identity().is_err());
}

#[test]
fn global_snapshot_policy_derives_layout_urls_and_rejects_substitution() {
    let root = "https://l14-prod-sg-patch-sirius.bilibiligame.net/prod/kr_fixture";
    let cfg = global_config(region::Region::Kr, root);
    assert!(cfg.validate().is_ok());
    let now = Utc::now();
    let valid = global_snapshot(region::Region::Kr, root);
    let target = valid.target(&cfg, now).unwrap();
    assert_eq!(target.layout, CatalogLayout::Global);
    assert_eq!(
        target.catalog_url,
        format!("{root}/asset/Android/catalog_1.0.0.104.bin")
    );
    assert_eq!(
        target.hash_url.as_deref(),
        Some(format!("{root}/asset/Android/catalog_1.0.0.104.hash").as_str())
    );
    assert_eq!(target.bundle_base_url, format!("{root}/asset/Android"));
    assert_eq!(
        target.remote_placeholder.as_deref(),
        Some("https://dummy.net/asset/Android")
    );
    assert_eq!(target.authorization, CdnAuthorization::None);
    // Locale selection derives the localized catalog and hash; the bundle directory is shared.
    for locale in CATALOG_LOCALES {
        let mut localized = cfg.clone();
        localized.catalog_locale = Some((*locale).into());
        assert!(localized.validate().is_ok());
        let t = valid.target(&localized, now).unwrap();
        assert_eq!(
            t.catalog_url,
            format!("{root}/asset/Android/catalog_1.0.0.104_{locale}.bin")
        );
        assert_eq!(
            t.hash_url.unwrap(),
            format!("{root}/asset/Android/catalog_1.0.0.104_{locale}.hash")
        );
        assert_eq!(t.bundle_base_url, target.bundle_base_url);
    }
    for bad in ["ja", "", "zh-hant", "../en", "en/../ko"] {
        let mut localized = cfg.clone();
        localized.catalog_locale = Some(bad.into());
        assert!(localized.validate().is_err(), "{bad}");
    }
    for case in 0..14 {
        let mut s = valid.clone();
        match case {
            0 => s.snapshot.catalog_url = Some("https://evil.example/asset/Android/c.bin".into()),
            1 => {
                s.snapshot.catalog_url = Some(format!("{root}/asset/Android/catalog_1.0.0.105.bin"))
            }
            2 => s.snapshot.bundle_base_url = Some(format!("{root}/asset")),
            3 => s.snapshot.catalog_layout = Some(CatalogLayout::Jp),
            4 => s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic),
            5 => s.snapshot.credential_ref = "SIRIUS_ANY_SECRET".into(),
            6 => s.snapshot.platform_hash = "h1".into(),
            7 => s.snapshot.platform_hash = GLOBAL_BASE_HASH.to_uppercase(),
            8 => s.snapshot.catalog_url = None,
            9 => s.snapshot.cdn_authorization = None,
            10 => s.snapshot.schema_version = 2,
            11 => s.snapshot.effective_cdn_root = "https://other.example/prod/kr_x".into(),
            12 => s.snapshot.region = Some(region::Region::En),
            _ => s.snapshot.resource_version = "..".into(),
        }
        assert!(
            matches!(s.target(&cfg, now), Err(Error::Snapshot)),
            "case {case}"
        );
    }
    // A Basic root cannot be made anonymous by a snapshot (or the reverse).
    let mut basic = cfg.clone();
    basic.cdn_roots.insert(
        root.into(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: "U".into(),
            credential_env: "P".into(),
        },
    );
    assert!(valid.target(&basic, now).is_err());
    let mut s = valid.clone();
    s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    s.snapshot.credential_ref = "P".into();
    assert!(s.target(&basic, now).is_ok());
    // JP keeps Basic and never selects a locale; `none` is refused there.
    let mut jp = config();
    jp.catalog_locale = Some("en".into());
    assert!(jp.validate().is_err());
    let mut jp = config();
    jp.cdn_roots.values_mut().next().unwrap().authorization = CdnAuthorization::None;
    assert!(jp.validate().is_err());
    // `none` must not carry secret references; `basic` needs both.
    let mut mixed = cfg.clone();
    mixed.cdn_roots.values_mut().next().unwrap().credential_env = "P".into();
    assert!(mixed.validate().is_err());
    let mut missing = cfg.clone();
    missing.cdn_roots.values_mut().next().unwrap().authorization = CdnAuthorization::Basic;
    assert!(missing.validate().is_err());
    // A JP-layout snapshot never satisfies a Global region, and a Global one never JP.
    let mut jp_snapshot = snapshot();
    jp_snapshot.snapshot.observed_at = now;
    jp_snapshot.snapshot.schema_version = 3;
    jp_snapshot.snapshot.region = Some(region::Region::Jp);
    jp_snapshot.snapshot.catalog_layout = Some(CatalogLayout::Global);
    jp_snapshot.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    jp_snapshot.snapshot.catalog_url =
        Some("https://static.example/asset/iOS/catalog_r1.bin".into());
    jp_snapshot.snapshot.bundle_base_url = Some("https://static.example/asset/iOS".into());
    assert!(jp_snapshot.target(&config(), now).is_err());
    // Schema 3 with JP layout is the same URL scheme as schema 2.
    jp_snapshot.snapshot.catalog_layout = Some(CatalogLayout::Jp);
    jp_snapshot.snapshot.catalog_url =
        Some("https://static.example/asset/r1/iOS/h1/catalog_main.bin".into());
    jp_snapshot.snapshot.bundle_base_url = Some("https://static.example/asset/r1/iOS/h1".into());
    assert_eq!(
        jp_snapshot.catalog_url(&config(), now).unwrap(),
        "https://static.example/asset/r1/iOS/h1/catalog_main.bin"
    );
    // Schema 1/2 must not carry schema-3 fields.
    let mut two = snapshot();
    two.snapshot.observed_at = now;
    two.snapshot.schema_version = 2;
    two.snapshot.region = Some(region::Region::Jp);
    assert!(two.target(&config(), now).is_ok());
    two.snapshot.catalog_layout = Some(CatalogLayout::Jp);
    assert!(two.target(&config(), now).is_err());
}

#[test]
fn receipts_written_before_explicit_bundle_bases_still_verify_as_jp() {
    // A 1.2.0 JP receipt: no layout, no bundle base; the base comes from the catalog URL.
    let old = format!(
        r#"{{"snapshot":{},"catalog_url":"https://static.example/asset/r1/iOS/h1/catalog_main.bin","bytes":1,"sha256":"{}","downloaded_at":"{}"}}"#,
        sonic_rs::to_string(&snapshot().snapshot).unwrap(),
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
