//! Documents that belong to several layers at once: shipped examples and the legacy region alias.
use crate::{
    export, region, service, storage, CdnAuth, CdnAuthorization, Config, Error, Receipt,
    SnapshotResponse,
};
use chrono::Utc;

#[test]
fn legacy_tw_inputs_and_snapshots_are_read_as_hk_and_never_emitted() {
    let _lock = region::tests::LEGACY_ALIAS_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let base = "https://l12-prod-hk-a.gamerfusiontech.com/prod/hk_fixture";
    let legacy_snapshot = format!(
        r#"{{"stale":false,"snapshot":{{"region":"tw","schema_version":2,"environment":"release",
        "platform":"Android","client_version":"1.0.1","protocol_version":"1.0.1","master_version":null,
        "resource_version":"r1","platform_hash":"h1","effective_cdn_root":"{base}",
        "credential_ref":"P","observed_at":"{}","source":"remote"}}}}"#,
        Utc::now().to_rfc3339()
    );
    let mut parsed = None;
    let warnings = region::tests::legacy_warnings(|| {
        // Download config (YAML), API snapshot, receipt and job request all accept the alias.
        let yaml = format!(
            "region: tw\ngame_api_root: http://127.0.0.1:9999\ninternal_token_env: T\n\
             environment: release\nclient_version: 1.0.1\noutput: out\n\
             cdn_roots:\n  {base}:\n    username_env: U\n    credential_env: P\n"
        );
        let cfg: Config = yaml_serde::from_str(&yaml).unwrap();
        let snapshot: SnapshotResponse = sonic_rs::from_str(&legacy_snapshot).unwrap();
        let receipt: Receipt = sonic_rs::from_str(&format!(
            r#"{{"snapshot":{},"catalog_url":"{base}/c","bytes":1,"sha256":"{}","downloaded_at":"{}"}}"#,
            sonic_rs::to_string(&snapshot.snapshot).unwrap().replace(r#""hk""#, r#""tw""#),
            "a".repeat(64),
            Utc::now().to_rfc3339()
        ))
        .unwrap();
        let request: crate::jobs::Request =
            sonic_rs::from_str(r#"{"region":"tw","profile":"p","operation":"update"}"#).unwrap();
        parsed = Some((cfg, snapshot, receipt, request));
    });
    assert_eq!(warnings, 1, "the deprecated alias warns once");
    let (cfg, snapshot, receipt, request) = parsed.unwrap();
    assert_eq!(cfg.region, region::Region::Hk);
    assert!(cfg.validate().is_ok());
    assert_eq!(
        cfg.api_url(false, "snapshot"),
        "http://127.0.0.1:9999/api/v1/snapshot"
    );
    let mut routed = cfg.clone();
    routed.regional_routes = true;
    assert_eq!(
        routed.api_url(true, "snapshot"),
        "http://127.0.0.1:9999/internal/v1/hk/snapshot"
    );
    assert_eq!(snapshot.snapshot.region, Some(region::Region::Hk));
    assert_eq!(
        snapshot.snapshot.region_identity().unwrap(),
        region::Region::Hk
    );
    // A schema-2 Global snapshot names no Global layout; it is never downloaded as JP layout.
    assert!(matches!(
        snapshot.catalog_url(&cfg, Utc::now()),
        Err(Error::Snapshot)
    ));
    assert_eq!(
        receipt.snapshot.region_identity().unwrap(),
        region::Region::Hk
    );
    assert_eq!(request.region, region::Region::Hk);
    // Canonical schema-3 snapshots and every re-serialized record use hk only.
    let canonical = legacy_snapshot
        .replace(r#""tw""#, r#""hk""#)
        .replace(r#""schema_version":2"#, r#""schema_version":3"#)
        .replace(r#""platform_hash":"h1""#, &format!(r#""platform_hash":"{}""#, "a".repeat(32)))
        .replace(
            r#""credential_ref":"P""#,
            &format!(
                r#""credential_ref":"","catalog_layout":"global","cdn_authorization":"none",
                "catalog_url":"{base}/asset/Android/catalog_r1.bin","bundle_base_url":"{base}/asset/Android""#
            ),
        );
    let mut anonymous = cfg.clone();
    anonymous.cdn_roots.insert(
        base.into(),
        CdnAuth {
            authorization: CdnAuthorization::None,
            username_env: String::new(),
            credential_env: String::new(),
        },
    );
    assert!(anonymous.validate().is_ok());
    assert_eq!(
        sonic_rs::from_str::<SnapshotResponse>(&canonical)
            .unwrap()
            .catalog_url(&anonymous, Utc::now())
            .unwrap(),
        format!("{base}/asset/Android/catalog_r1.bin")
    );
    for json in [
        sonic_rs::to_string(&snapshot).unwrap(),
        sonic_rs::to_string(&receipt).unwrap(),
        sonic_rs::to_string(&request).unwrap(),
    ] {
        assert!(json.contains(r#""region":"hk""#), "{json}");
        assert!(!json.contains(r#""tw""#), "{json}");
    }
    // An hk snapshot never satisfies another Global region.
    let mut en = cfg.clone();
    en.region = region::Region::En;
    assert!(snapshot.catalog_url(&en, Utc::now()).is_err());
}

/// Every shipped example document decodes with its own type (unknown fields rejected) and,
/// where validation needs no files or secrets, passes it. Global examples are checked below.
#[test]
fn shipped_root_examples_parse_and_validate() {
    let download: Config =
        yaml_serde::from_str(include_str!("../../sirius-asset-config.example.yaml")).unwrap();
    assert_eq!(download.region, region::Region::Jp);
    assert!(download
        .cdn_roots
        .values()
        .all(|auth| auth.authorization == CdnAuthorization::Basic));
    download.validate().unwrap();

    let export: export::ExportConfig =
        yaml_serde::from_str(include_str!("../../export-config.example.yaml")).unwrap();
    export.validate().unwrap();

    let storage: storage::Config =
        yaml_serde::from_str(include_str!("../../storage-config.example.yaml")).unwrap();
    storage.validate().unwrap();

    let publish: storage::Command =
        yaml_serde::from_str(include_str!("../../publish-config.example.yaml")).unwrap();
    assert_eq!(publish.region, region::Region::Jp);
    publish.storage.validate().unwrap();

    let service: service::ServiceConfig =
        yaml_serde::from_str(include_str!("../../sirius-service-config.example.yaml")).unwrap();
    let profile = &service.profiles["jp-full"];
    assert_eq!(profile.region, region::Region::Jp);
    assert!(profile.download_config.is_some() && profile.export_config.is_some());
    assert!(profile.storage_config.is_none() && profile.input.is_none());
}

#[test]
fn global_examples_are_anonymous_and_accept_their_catalog_locale() {
    for (name, source, locale) in [
        ("hk", include_str!("../../docs/examples/hk.yaml"), "zh-Hant"),
        ("en", include_str!("../../docs/examples/en.yaml"), "en"),
        ("kr", include_str!("../../docs/examples/kr.yaml"), "ko"),
    ] {
        let mut cfg: Config = yaml_serde::from_str(source).unwrap();
        assert_eq!(cfg.region.name(), name);
        cfg.validate().unwrap();
        let (root, auth) = cfg.cdn_roots.iter().next().unwrap();
        assert!(root.contains(&format!("/prod/{name}_")), "{root}");
        assert_eq!(auth.authorization, CdnAuthorization::None);
        let report = cfg.check_secrets();
        assert!(!report.missing_env.iter().any(|n| n.contains("CDN")));
        cfg.catalog_locale = Some(locale.into());
        cfg.validate().unwrap();
    }
}
