//! Download configuration: roots, secrets and network limits, all without a request.
use super::{config, global_config, upstream};
use crate::{config::is_cdn_root, network, CatalogClient, CdnAuth, Config};
use sirius_asset_catalog::{CdnAuthorization, CATALOG_LOCALES};
use sirius_asset_core::{
    region::{Platform, Region},
    Error,
};
use sirius_asset_testkit::{documents, env::Variable};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

#[test]
fn config_rejects_remote_plaintext_and_cdn_plaintext() {
    let mut cfg = config();
    assert!(cfg.validate().is_ok());
    cfg.game_api_root = "http://api.example".into();
    assert!(cfg.validate().is_err());
    cfg = config();
    cfg.cdn_roots = BTreeMap::from([(
        "http://127.0.0.1:99".into(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: "A".into(),
            credential_env: "B".into(),
        },
    )]);
    assert!(cfg.validate().is_err());
    // The public constructor always validates, so nothing outside of the crate can use such a CDN.
    let refused = CatalogClient::new(cfg, upstream::IDENTITY);
    assert!(matches!(refused, Err(Error::Config)));
}

/// The check before a download and the check of the completion tokens both rely on the list.
#[test]
fn every_variable_of_a_download_is_among_its_secrets() {
    let document = r#"{
        "game_api_root": "https://api.example",
        "internal_token_env": "INTERNAL",
        "refresh_token_env": "REFRESH",
        "environment": "release",
        "client_version": "1.0.3",
        "output": "unused",
        "cdn_roots": {"https://a.example": {"username_env": "USER", "credential_env": "PASSWORD"}},
        "network": {
            "api_proxy": {"url_env": "API_PROXY", "authorization_env": "API_PROXY_LOGIN"},
            "cdn_proxy": {"url_env": "CDN_PROXY"}
        },
        "assets": {"decrypt": {"key_hex_env": "KEY", "nonce_seed_hex_env": "SEED"}}
    }"#;
    let (fields, names): (BTreeSet<_>, BTreeSet<_>) =
        documents::variables(document).into_iter().unzip();
    let mut config: Config = sonic_rs::from_str(document).unwrap();
    config.validate().unwrap();
    let names: BTreeSet<_> = names.iter().map(String::as_str).collect();
    assert_eq!(config.secret_env_names(), names);
    let sources = [
        include_str!("../config.rs"),
        include_str!("../config/assets.rs"),
        include_str!("../network.rs"),
        include_str!("../proxy.rs"),
    ];
    assert_eq!(documents::variable_fields(&sources), fields);
    // An anonymous root has none.
    let root = config.cdn_roots.values_mut().next().unwrap();
    root.authorization = CdnAuthorization::None;
    assert_eq!(config.secret_env_names().len(), names.len() - 2);
}

#[test]
fn regional_roots_keep_their_prefix_and_the_reserved_region_is_refused() {
    let mut cfg = config();
    cfg.region = Region::En;
    cfg.client_version = "1.0.1".into();
    cfg.cdn_roots = BTreeMap::from([(
        "https://cdn.example/prod/en_fixture".into(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: "U".into(),
            credential_env: "P".into(),
        },
    )]);
    assert!(cfg.validate().is_ok());
    assert!(is_cdn_root("https://cdn.example/prod/en_fixture"));
    cfg.region = Region::Cn;
    assert!(cfg.validate().is_err());
    for bad in [
        "https://cdn.example/prod/../en",
        "https://cdn.example/%2f/prod",
        "https://cdn.example/prod/en?x=1",
        "https://cdn.example/prod/en/",
    ] {
        assert!(!is_cdn_root(bad), "{bad}");
    }
}

#[test]
fn only_global_configurations_take_a_locale_or_an_anonymous_root() {
    let root = "https://l14-prod-sg-patch-sirius.bilibiligame.net/prod/kr_fixture";
    let cfg = global_config(Region::Kr, root);
    assert!(cfg.validate().is_ok());
    for locale in CATALOG_LOCALES {
        let mut localized = cfg.clone();
        localized.catalog_locale = Some((*locale).into());
        assert!(localized.validate().is_ok());
    }
    for bad in ["ja", "", "zh-hant", "../en", "en/../ko"] {
        let mut localized = cfg.clone();
        localized.catalog_locale = Some(bad.into());
        assert!(localized.validate().is_err(), "{bad}");
    }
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
}

#[test]
fn snapshots_must_agree_with_every_configured_identity() {
    let mut cfg = config();
    let expected = cfg.expected();
    assert_eq!(expected.region, Region::Jp);
    assert_eq!(expected.platform, Platform::Ios);
    assert_eq!(expected.environment, "release");
    assert_eq!(expected.client_version, "1.0.4");
    // The JP default protocol is 1.0.4 (API 1.3.2 and later).
    assert_eq!(expected.protocol_version, "1.0.4");
    assert_eq!(expected.locale, None);
    let access = expected.cdn_roots["https://static.example"];
    assert_eq!(expected.cdn_roots.len(), 1);
    assert_eq!(access.authorization, CdnAuthorization::Basic);
    assert_eq!(access.credential_ref, "PASSWORD");
    cfg.protocol_version = Some("1.0.3".into());
    cfg.platform = Some(Platform::Android);
    assert_eq!(cfg.expected().protocol_version, "1.0.3");
    assert_eq!(cfg.expected().platform, Platform::Android);
    let mut global = global_config(Region::Kr, "https://cdn.example/prod/kr_fixture");
    global.catalog_locale = Some("ko".into());
    let expected = global.expected();
    assert_eq!(expected.region, Region::Kr);
    assert_eq!(expected.platform, Platform::Android);
    assert_eq!(expected.client_version, "1.0.1");
    assert_eq!(expected.protocol_version, "1.0.3");
    assert_eq!(expected.locale, Some("ko"));
    let access = expected.cdn_roots["https://cdn.example/prod/kr_fixture"];
    assert_eq!(access.authorization, CdnAuthorization::None);
    assert_eq!(access.credential_ref, "");
}

#[test]
fn offline_check_reports_missing_and_invalid_fields_without_secret_values() {
    let mut cfg = config();
    let variables = ["INTERNAL", "API", "USER", "PASS"].map(|name| Variable::new(name, ""));
    let [internal, api, user, password] = &variables;
    cfg.internal_token_env = internal.name().into();
    cfg.refresh_token_env = Some(api.name().into());
    cfg.cdn_roots.values_mut().for_each(|auth| {
        auth.username_env = user.name().into();
        auth.credential_env = password.name().into();
    });
    // An empty variable is as good as none.
    let report = cfg.check().unwrap();
    assert!(!report.ready);
    assert!(variables
        .iter()
        .all(|variable| report.missing_env.contains(variable.name())));
    variables.iter().for_each(Variable::unset);
    let report = cfg.check().unwrap();
    assert!(!report.ready);
    assert_eq!(report.missing_env.len(), 4);
    for variable in &variables {
        variable.set("private-fixture-value");
    }
    assert!(!cfg.check().unwrap().ready); // API and internal tokens may not be shared.
    api.set("different-api-fixture");
    assert!(cfg.check().unwrap().ready);
    let key = upstream::bundle_key();
    cfg.assets = Some(upstream::assets(Some(&key)));
    assert!(cfg.check().unwrap().ready);
    key[0].set("private-invalid-key-value");
    let report = cfg.check().unwrap();
    assert!(!report.ready);
    assert!(report.invalid_fields.contains(&"bundle_key_or_nonce_seed"));
    let json = sonic_rs::to_string(&report).unwrap();
    assert!(!json.contains("private-fixture-value"));
    assert!(!json.contains("private-invalid-key-value"));
}

#[test]
fn cache_limits_are_optional_positive_and_need_a_cache() {
    for (yaml, valid) in [
        ("{}", true),
        ("{cache_directory: cache}", true),
        ("{cache_directory: cache, cache_max_bytes: 1}", true),
        ("{cache_directory: cache, cache_max_entries: 1000000}", true),
        ("{cache_directory: cache, cache_max_bytes: 0}", false),
        ("{cache_directory: cache, cache_max_entries: 0}", false),
        (
            "{cache_directory: cache, cache_max_entries: 1000001}",
            false,
        ),
        ("{cache_max_bytes: 1}", false),
        ("{cache_max_entries: 1}", false),
        ("{cache_directory: '', cache_max_bytes: 1}", false),
        ("{max_missing_files: 1000}", true),
        ("{max_missing_files: 1001}", false),
    ] {
        let mut cfg = config();
        cfg.assets = Some(yaml_serde::from_str(yaml).unwrap());
        assert_eq!(cfg.validate().is_ok(), valid, "{yaml}");
    }
}

#[test]
fn download_network_policy_defaults_caps_backoff_and_rejects_invalid_values() {
    let defaults = network::Network::default();
    defaults.validate().unwrap();
    assert_eq!(defaults.snapshot_retry.delay_ms, 500);
    assert_eq!(defaults.catalog_retry.attempts, 3);
    assert_eq!(defaults.asset_retry.delay(7), Duration::from_millis(5000));
    for yaml in [
        "connect_timeout_ms: 0",
        "download_timeout_ms: 300001",
        "snapshot_timeout_ms: 0",
        "refresh_timeout_ms: 0",
        "revalidate_interval_ms: 120001",
        "asset_retry: {attempts: 0}",
        "catalog_retry: {attempts: 9}",
        "snapshot_retry: {delay_ms: 1000, max_delay_ms: 500}",
    ] {
        assert!(
            yaml_serde::from_str::<network::Network>(yaml)
                .unwrap()
                .validate()
                .is_err(),
            "{yaml}"
        );
    }
    for error in [
        Error::Status(403),
        Error::Catalog,
        Error::Verification,
        Error::Bundle,
        Error::Secret,
    ] {
        assert!(!defaults.asset_retry.retry(&error, 0));
    }
}
