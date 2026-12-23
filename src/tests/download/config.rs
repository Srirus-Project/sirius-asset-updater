//! Download configuration: roots, secrets and network limits, all without a request.
use super::upstream::enable_assets;
use crate::{network, tests::config, CdnAuth, CdnAuthorization, Error};
use std::{collections::BTreeMap, time::Duration};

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
}

#[test]
fn offline_check_reports_missing_and_invalid_fields_without_secret_values() {
    let mut cfg = config();
    let id = uuid::Uuid::new_v4().simple().to_string();
    cfg.internal_token_env = format!("CHECK_INTERNAL_{id}");
    cfg.refresh_token_env = Some(format!("CHECK_API_{id}"));
    cfg.cdn_roots.values_mut().for_each(|auth| {
        auth.username_env = format!("CHECK_USER_{id}");
        auth.credential_env = format!("CHECK_PASS_{id}");
    });
    let report = cfg.check().unwrap();
    assert!(!report.ready);
    assert_eq!(report.missing_env.len(), 4);
    for name in &report.missing_env {
        std::env::set_var(name, "private-fixture-value");
    }
    assert!(!cfg.check().unwrap().ready); // API and internal tokens may not be shared.
    std::env::set_var(
        cfg.refresh_token_env.as_ref().unwrap(),
        "different-api-fixture",
    );
    assert!(cfg.check().unwrap().ready);
    enable_assets(&mut cfg, true);
    let decrypt = cfg.assets.as_ref().unwrap().decrypt.as_ref().unwrap();
    std::env::set_var(&decrypt.key_hex_env, "private-invalid-key-value");
    let report = cfg.check().unwrap();
    assert!(!report.ready);
    assert!(report.invalid_fields.contains(&"bundle_key_or_nonce_seed"));
    let json = sonic_rs::to_string(&report).unwrap();
    assert!(!json.contains("private-fixture-value"));
    assert!(!json.contains("private-invalid-key-value"));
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
