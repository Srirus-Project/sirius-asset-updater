//! What a snapshot must agree with before a download, and the addresses derived from it.
use crate::{
    CatalogLayout, CdnAccess, CdnAuthorization, Expected, SnapshotResponse, VersionPolicy,
    CATALOG_LOCALES,
};
use chrono::{Duration, Utc};
use sirius_asset_core::{
    region::{Platform, Region},
    Error,
};
use sirius_asset_testkit::snapshot::{Snapshot, GLOBAL_HASH};
use std::collections::BTreeMap;

const JP_ROOT: &str = "https://static.example";
const ANONYMOUS: CdnAccess = CdnAccess {
    authorization: CdnAuthorization::None,
    credential_ref: "",
};

fn basic(credential_ref: &str) -> CdnAccess<'_> {
    CdnAccess {
        authorization: CdnAuthorization::Basic,
        credential_ref,
    }
}

/// The answer of a Game API with this snapshot.
fn answer(snapshot: &Snapshot) -> SnapshotResponse {
    let snapshot = sonic_rs::to_string(snapshot).unwrap();
    sonic_rs::from_str(&format!(r#"{{"snapshot":{snapshot},"stale":false}}"#)).unwrap()
}

/// What agrees with [`Snapshot::jp`].
fn jp_expected() -> Expected<'static> {
    Expected {
        region: Region::Jp,
        platform: Platform::Ios,
        environment: "release",
        client_version: "1.0.4",
        protocol_version: "1.0.4",
        version_policy: VersionPolicy::Exact,
        cdn_roots: BTreeMap::from([(JP_ROOT, basic("PASSWORD"))]),
        locale: None,
    }
}

/// What agrees with [`Snapshot::global`].
fn global_expected(region: Region, root: &str) -> Expected<'_> {
    Expected {
        region,
        platform: Platform::Android,
        client_version: "1.0.1",
        protocol_version: "1.0.3",
        cdn_roots: BTreeMap::from([(root, ANONYMOUS)]),
        ..jp_expected()
    }
}

#[test]
fn snapshot_policy_rejects_stale_identity_paths_and_secret_substitution() {
    let expected = jp_expected();
    let valid = answer(&Snapshot::jp(JP_ROOT));
    let now = Utc::now();
    assert_eq!(
        valid.catalog_url(&expected, now).unwrap(),
        "https://static.example/asset/r1/iOS/h1/catalog_main.bin"
    );
    for case in 0..10 {
        let mut s = valid.clone();
        s.snapshot.observed_at = now;
        match case {
            0 => s.stale = true,
            1 => s.snapshot.observed_at = now - Duration::seconds(301),
            2 => s.snapshot.observed_at = now + Duration::seconds(1),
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
        assert!(s.catalog_url(&expected, now).is_err(), "case {case}");
    }
    // Legacy API (schema 1, JP 1.0.3): accepted only when the profile pins 1.0.3.
    let mut legacy = valid;
    legacy.snapshot.schema_version = 1;
    legacy.snapshot.region = None;
    legacy.snapshot.client_version = "1.0.3".into();
    legacy.snapshot.protocol_version = "1.0.3".into();
    let mut pinned = Expected {
        client_version: "1.0.3",
        ..jp_expected()
    };
    assert!(legacy.catalog_url(&pinned, now).is_err());
    pinned.protocol_version = "1.0.3";
    assert!(legacy.catalog_url(&pinned, now).is_ok());
}

#[test]
fn regional_snapshots_require_explicit_identity_and_keep_cdn_prefixes() {
    let base = "https://cdn.example/prod/en_fixture";
    let expected = Expected {
        cdn_roots: BTreeMap::from([(base, basic("P"))]),
        ..global_expected(Region::En, base)
    };
    let mut s = answer(&Snapshot::jp(base));
    s.snapshot.region = Some(Region::En);
    s.snapshot.platform = "Android".into();
    s.snapshot.client_version = "1.0.1".into();
    s.snapshot.protocol_version = "1.0.3".into();
    s.snapshot.credential_ref = "P".into();
    // Global snapshots must state the Global layout (schema 3); schema 2 is JP layout only.
    assert_eq!(s.snapshot.schema_version, 2);
    assert!(s.catalog_url(&expected, Utc::now()).is_err());
    s.snapshot.schema_version = 3;
    s.snapshot.platform_hash = GLOBAL_HASH.into();
    s.snapshot.catalog_layout = Some(CatalogLayout::Global);
    s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    s.snapshot.catalog_url = Some(format!("{base}/asset/Android/catalog_r1.bin"));
    s.snapshot.bundle_base_url = Some(format!("{base}/asset/Android"));
    assert_eq!(
        s.catalog_url(&expected, Utc::now()).unwrap(),
        "https://cdn.example/prod/en_fixture/asset/Android/catalog_r1.bin"
    );
    for region in [
        None,
        Some(Region::Jp),
        Some(Region::Hk),
        Some(Region::Kr),
        Some(Region::Cn),
    ] {
        let mut wrong = s.clone();
        wrong.snapshot.region = region;
        assert!(wrong.catalog_url(&expected, Utc::now()).is_err());
    }
    s.snapshot.schema_version = 1;
    s.snapshot.region = None;
    assert!(s.catalog_url(&expected, Utc::now()).is_err());
}

#[test]
fn global_snapshot_policy_derives_layout_urls_and_rejects_substitution() {
    let root = "https://l14-prod-sg-patch-sirius.bilibiligame.net/prod/kr_fixture";
    let expected = global_expected(Region::Kr, root);
    let valid = answer(&Snapshot::global("kr", root));
    let now = Utc::now();
    let target = valid.target(&expected, now).unwrap();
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
        let localized = Expected {
            locale: Some(*locale),
            ..expected.clone()
        };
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
            7 => s.snapshot.platform_hash = GLOBAL_HASH.to_uppercase(),
            8 => s.snapshot.catalog_url = None,
            9 => s.snapshot.cdn_authorization = None,
            10 => s.snapshot.schema_version = 2,
            11 => s.snapshot.effective_cdn_root = "https://other.example/prod/kr_x".into(),
            12 => s.snapshot.region = Some(Region::En),
            _ => s.snapshot.resource_version = "..".into(),
        }
        assert!(
            matches!(s.target(&expected, now), Err(Error::Snapshot)),
            "case {case}"
        );
    }
    // A Basic root cannot be made anonymous by a snapshot (or the reverse).
    let mut password = expected;
    password.cdn_roots.insert(root, basic("P"));
    assert!(valid.target(&password, now).is_err());
    let mut s = valid;
    s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    s.snapshot.credential_ref = "P".into();
    assert!(s.target(&password, now).is_ok());
}

#[test]
fn jp_snapshots_keep_their_layout_in_every_schema() {
    let jp = answer(&Snapshot::jp(JP_ROOT));
    let now = Utc::now();
    // A JP-layout snapshot never satisfies a Global region, and a Global one never JP.
    let mut three = jp.clone();
    three.snapshot.schema_version = 3;
    three.snapshot.catalog_layout = Some(CatalogLayout::Global);
    three.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    three.snapshot.catalog_url = Some("https://static.example/asset/iOS/catalog_r1.bin".into());
    three.snapshot.bundle_base_url = Some("https://static.example/asset/iOS".into());
    assert!(three.target(&jp_expected(), now).is_err());
    // Schema 3 with JP layout is the same URL scheme as schema 2.
    three.snapshot.catalog_layout = Some(CatalogLayout::Jp);
    three.snapshot.catalog_url =
        Some("https://static.example/asset/r1/iOS/h1/catalog_main.bin".into());
    three.snapshot.bundle_base_url = Some("https://static.example/asset/r1/iOS/h1".into());
    assert_eq!(
        three.target(&jp_expected(), now).unwrap(),
        jp.target(&jp_expected(), now).unwrap()
    );
    // There is no localized JP catalog.
    let localized = Expected {
        locale: Some("en"),
        ..jp_expected()
    };
    assert!(jp.target(&localized, now).is_err());
    // Schema 1/2 must not carry schema-3 fields.
    let mut two = jp;
    assert!(two.target(&jp_expected(), now).is_ok());
    two.snapshot.catalog_layout = Some(CatalogLayout::Jp);
    assert!(two.target(&jp_expected(), now).is_err());
}

#[test]
fn newer_versions_need_the_at_least_policy_and_nothing_else_becomes_optional() {
    let current = answer(&Snapshot::global("kr", JP_ROOT));
    // A snapshot must not be newer than the clock.
    let now = Utc::now();
    let snapshot = |client: &str, protocol: &str| {
        let mut answer = current.clone();
        answer.snapshot.client_version = client.into();
        answer.snapshot.protocol_version = protocol.into();
        answer
    };
    let exact = global_expected(Region::Kr, JP_ROOT);
    assert_eq!(exact.version_policy, VersionPolicy::default());
    let at_least = Expected {
        version_policy: VersionPolicy::AtLeast,
        ..exact.clone()
    };
    // Both policies accept the configured versions, client 1.0.1 with protocol 1.0.3.
    for (client, protocol, newer) in [
        ("1.0.1", "1.0.3", false),
        ("1.3.0", "1.0.3", true),
        ("1.0.1", "1.0.10", true),
        ("2.0", "1.1", true),
    ] {
        let snapshot = snapshot(client, protocol);
        assert!(snapshot.target(&at_least, now).is_ok(), "{client}");
        assert_eq!(snapshot.target(&exact, now).is_err(), newer, "{client}");
    }
    for (client, protocol) in [
        ("1.0.0", "1.0.3"),
        ("1.3.0", "1.0.2"),
        ("1.3.0-beta", "1.0.3"),
        ("1.3.0", ""),
        ("../1.3.0", "1.0.3"),
    ] {
        let result = snapshot(client, protocol).target(&at_least, now);
        assert!(matches!(result, Err(Error::Snapshot)), "{client}");
    }
    for case in 0..6 {
        let mut other = snapshot("1.3.0", "1.0.3");
        match case {
            0 => other.snapshot.region = Some(Region::En),
            1 => other.snapshot.platform = "iOS".into(),
            2 => other.snapshot.environment = "review".into(),
            3 => other.snapshot.schema_version = 2,
            4 => other.snapshot.catalog_layout = Some(CatalogLayout::Jp),
            _ => other.snapshot.effective_cdn_root = "https://other.example".into(),
        }
        assert!(other.target(&at_least, now).is_err(), "case {case}");
    }
}

#[test]
fn legacy_snapshots_stay_at_their_protocol_under_every_policy() {
    let mut legacy = answer(&Snapshot::jp(JP_ROOT));
    let now = Utc::now();
    legacy.snapshot.schema_version = 1;
    legacy.snapshot.region = None;
    let mut expected = jp_expected();
    expected.version_policy = VersionPolicy::AtLeast;
    // The default JP protocol is 1.0.4, so a legacy snapshot is too old for it.
    for (configured, reported, accepted) in [
        ("1.0.4", "1.0.3", false),
        ("1.0.4", "1.0.4", false),
        ("1.0.3", "1.0.4", false),
        ("1.0.3", "1.0.3", true),
    ] {
        expected.protocol_version = configured;
        legacy.snapshot.protocol_version = reported.into();
        let result = legacy.target(&expected, now);
        assert_eq!(result.is_ok(), accepted, "{configured} {reported}");
    }
}
