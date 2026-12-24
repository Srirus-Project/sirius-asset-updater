use super::*;
use crate::tests::config;
use sirius_asset_core::provider::Provider;
use sirius_asset_media::{Retry, Strategy};
use sirius_asset_testkit::documents;
use std::collections::BTreeSet;

#[test]
fn secrets_ready_requires_the_split_acb_secret_a_job_would_read() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config(root.path());
    let cri = format!("SIRIUS_TEST_CRI_{}", std::process::id());
    let split = format!("SIRIUS_TEST_SPLIT_{}", std::process::id());
    std::env::set_var(&cri, "1234567");
    std::env::remove_var(&split);
    cfg.cri_key_env = cri.clone();
    cfg.split_acb_xor_env = None;
    assert!(cfg.secrets_ready());
    // Configured but unset: decoded media (and the cache fingerprint) would fail the job.
    cfg.split_acb_xor_env = Some(split.clone());
    assert!(!cfg.secrets_ready());
    cfg.cache_directory = Some(root.path().join("cache"));
    assert!(!cfg.secrets_ready());
    std::env::set_var(&split, "90");
    assert!(cfg.secrets_ready());
    std::env::remove_var(&cri);
    assert!(!cfg.secrets_ready());
    std::env::remove_var(&split);
}

#[test]
fn every_variable_of_an_export_is_among_its_secrets() {
    let document = r#"{"input": "in", "output": "out", "ffmpeg": "ffmpeg", "cri_key_env": "KEY",
        "split_acb_xor_env": "BYTE"}"#;
    let (fields, names): (Vec<_>, Vec<_>) = documents::variables(document).into_iter().unzip();
    let config: ExportConfig = sonic_rs::from_str(document).unwrap();
    assert_eq!(config.secret_env_names().collect::<Vec<_>>(), names);
    let sources = [include_str!("../config.rs")];
    assert_eq!(
        documents::variable_fields(&sources),
        BTreeSet::from_iter(fields)
    );
}

#[test]
fn media_retry_config_defaults_to_single_attempt_and_is_bounded() {
    use crate::MediaRetry;
    let base = "input: in\noutput: out\ncri_key_env: KEY\nffmpeg: ffmpeg\n";
    let cfg: ExportConfig = yaml_serde::from_str(base).unwrap();
    assert_eq!(cfg.media_retry, MediaRetry::default());
    assert_eq!(cfg.media_retry.attempts, 1);
    cfg.validate().unwrap();
    for valid in [
        "{attempts: 8, delay_ms: 0, max_delay_ms: 0}",
        "{attempts: 4, delay_ms: 1000, max_delay_ms: 4000}",
        "{attempts: 2, delay_ms: 60000, max_delay_ms: 60000}",
        "{attempts: 3}",
    ] {
        let cfg: ExportConfig =
            yaml_serde::from_str(&format!("{base}media_retry: {valid}\n")).unwrap();
        assert!(cfg.validate().is_ok(), "rejected {valid}");
    }
    for invalid in [
        "{attempts: 0}",
        "{attempts: 9}",
        "{attempts: 2, delay_ms: 60001, max_delay_ms: 60001}",
        "{attempts: 2, max_delay_ms: 60001}",
        "{attempts: 2, delay_ms: 5000, max_delay_ms: 4000}",
    ] {
        let cfg: ExportConfig =
            yaml_serde::from_str(&format!("{base}media_retry: {invalid}\n")).unwrap();
        assert!(cfg.validate().is_err(), "accepted {invalid}");
    }
    for unknown in [
        "{attempts: 2, initial_backoff_ms: 10}",
        "{attempts: 2, jitter: true}",
    ] {
        assert!(
            yaml_serde::from_str::<ExportConfig>(&format!("{base}media_retry: {unknown}\n"))
                .is_err(),
            "accepted {unknown}"
        );
    }
    let retry = MediaRetry {
        attempts: 8,
        delay_ms: 1000,
        max_delay_ms: 4000,
    };
    let retry = Retry::from(retry);
    assert_eq!(
        (retry.attempts, retry.delay_ms, retry.max_delay_ms),
        (8, 1000, 4000)
    );
}

#[test]
fn media_backend_and_concurrency_are_checked_before_a_run() {
    use sirius_asset_journal::options::media_backend::Backend;
    assert!(yaml_serde::from_str::<Backend>("unknown").is_err());
    assert_eq!(Backend::default(), Backend::Cli);
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config(root.path());
    for (backend, strategy, available) in [
        ("cli", Strategy::Cli, true),
        ("auto", Strategy::Auto, true),
        ("ffi", Strategy::Ffi, cfg!(feature = "media-ffi")),
    ] {
        cfg.media_backend = yaml_serde::from_str(backend).unwrap();
        assert_eq!(cfg.strategy(), strategy);
        assert_eq!(cfg.validate().is_ok(), available, "{backend}");
    }
    cfg.media_backend = Backend::Cli;
    for (concurrency, accepted) in [(0, false), (1, true), (4, true), (5, false)] {
        cfg.media_concurrency = concurrency;
        assert_eq!(cfg.validate().is_ok(), accepted, "{concurrency}");
    }
}

#[test]
fn export_selection_and_format_configuration_fail_closed() {
    use sirius_asset_journal::options::{ImageExport, Selection};
    let default = Selection::default();
    assert!(default.full());
    let selected: Selection = yaml_serde::from_str(
        "providers: [unity]\nunity_class_ids: [28, 213]\nembedded_audio: false",
    )
    .unwrap();
    selected.validate().unwrap();
    assert!(!selected.full());
    assert!(selected.provider(Provider::EncryptedBundle));
    assert!(!selected.provider(Provider::Cri));
    assert!(selected.class(28));
    assert!(!selected.class(114));
    for text in [
        "providers: [cri]\nunity_class_ids: [28]",
        "providers: [unity, unity]",
        "unity_class_ids: [0]",
        "unity_class_ids: [28, 28]",
    ] {
        assert!(yaml_serde::from_str::<Selection>(text)
            .unwrap()
            .validate()
            .is_err());
    }
    assert!(yaml_serde::from_str::<Selection>("providers: [sekai]").is_err());
    assert!(yaml_serde::from_str::<ImageExport>("format: jpeg\nquality: 90").is_err());
    assert!(yaml_serde::from_str::<ImageExport>(
        "format: jpeg\nquality: 0\nbackground: [255,255,255]"
    )
    .unwrap()
    .validate()
    .is_err());
    let cfg: ExportConfig =
        yaml_serde::from_str(include_str!("../../../../export-config.example.yaml")).unwrap();
    assert!(cfg.selection.full());
    cfg.image.validate().unwrap();
}

#[test]
fn image_rules_are_checked_with_the_configuration() {
    let load = |rules: &str| {
        let base = "input: in\noutput: out\ncri_key_env: KEY\nffmpeg: ffmpeg\n";
        let config: Result<ExportConfig, _> = yaml_serde::from_str(&format!("{base}{rules}"));
        config.map_err(|_| Error::Config)?.validate()
    };
    for valid in [
        "",
        "image_rules: []",
        "image_rules: [{pattern: /Thumbnail/, image: {format: webp, quality: 85}}]",
    ] {
        assert!(load(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "image_rules: [{pattern: '(', image: {format: webp}}]",
        "image_rules: [{pattern: a, image: []}]",
        "image_rules: [{pattern: a, formats: [webp]}]",
    ] {
        assert!(matches!(load(invalid), Err(Error::Config)), "{invalid}");
    }
}

#[test]
fn motion_files_are_off_and_need_decoded_mono_behaviours() {
    let load = |options: &str| {
        let base = "input: in\noutput: out\ncri_key_env: KEY\nffmpeg: ffmpeg\n";
        let config: ExportConfig = yaml_serde::from_str(&format!("{base}{options}")).unwrap();
        (config.live2d.motion3, config.validate().is_ok())
    };
    assert_eq!(load(""), (false, true));
    assert_eq!(load("live2d: {motion3: true}"), (true, true));
    let raw = "read_kinds: {classes: {114: object_raw}}";
    assert_eq!(load(raw), (false, true));
    assert_eq!(
        load(&format!("live2d: {{motion3: true}}\n{raw}")),
        (true, false)
    );
}
