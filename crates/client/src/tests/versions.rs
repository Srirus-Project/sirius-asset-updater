//! Client and protocol versions that are newer than the configured ones.
use super::{config, global_config, upstream::Upstream};
use crate::{Config, Progress};
use sirius_asset_catalog::{verify, Receipt, VersionPolicy, Versions};
use sirius_asset_core::{log, region::Region, Error};
use sirius_asset_testkit::{
    catalog::{catalog, catalog_fixture, CRI_PROVIDER},
    log::Capture,
};
use std::path::Path;
use tokio::sync::watch;

/// Servers of a game that was updated to client 1.1.0, and a client configured for 1.0.4.
async fn updated_game(output: &Path, policy: VersionPolicy) -> Upstream {
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.into();
    upstream.config.version_policy = policy;
    upstream.enable_assets(false);
    upstream.put_catalog(catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    ));
    upstream.cdn.put("sound", "@UTFfixture");
    upstream.api.update(|snapshot| {
        assert_eq!(snapshot.client_version, "1.0.4");
        snapshot.client_version = "1.1.0".into();
    });
    upstream
}

/// The versions in the log, one entry per run that names them.
fn logged_versions(capture: &Capture) -> Vec<[String; 2]> {
    let events = capture.events().into_iter();
    events
        .filter(|event| {
            event
                .fields
                .get("stage")
                .is_some_and(|s| s == "snapshot_versions")
        })
        .map(|event| {
            assert_eq!(event.target, log::ROOT);
            ["client_version", "protocol_version"].map(|name| event.fields[name].clone())
        })
        .collect()
}

#[tokio::test]
async fn an_updated_game_is_refused_until_the_policy_allows_newer_versions() {
    let dir = tempfile::tempdir().unwrap();
    let capture = Capture::start();
    let upstream = updated_game(dir.path(), VersionPolicy::Exact).await;
    let result = upstream.client().fetch().await;
    assert!(matches!(result, Err(Error::Snapshot)));
    assert!(upstream.cdn.requests().is_empty());

    let upstream = updated_game(dir.path(), VersionPolicy::AtLeast).await;
    let path = upstream.client().fetch().await.unwrap();
    // Receipts name what was downloaded, not what was configured.
    let receipt = std::fs::read(path.join("receipt.json")).unwrap();
    let receipt: Receipt = sonic_rs::from_slice(&receipt).unwrap();
    assert_eq!(receipt.snapshot.client_version, "1.1.0");
    assert_eq!(receipt.snapshot.protocol_version, "1.0.4");
    verify::verify(&path).await.unwrap();
    let expected = ["1.1.0", "1.0.4"].map(String::from);
    assert_eq!(logged_versions(&capture), [expected]);
}

/// Whoever watches a run learns what it works on also when it fails, but not from a snapshot that is refused.
#[tokio::test]
async fn progress_names_the_versions_of_an_accepted_snapshot_only() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = updated_game(dir.path(), VersionPolicy::AtLeast).await;
    upstream.cdn.answer("catalog_main.bin", 404, "");
    let (sender, receiver) = watch::channel(Progress::default());
    let mut client = upstream.client();
    client.set_download_progress(sender);
    let result = client.fetch().await;
    assert!(matches!(result, Err(Error::Status(404))));
    let expected = Progress {
        versions: Some(Versions {
            resource_version: "r1".into(),
            client_version: "1.1.0".into(),
            protocol_version: "1.0.4".into(),
        }),
        ..Progress::default()
    };
    assert_eq!(*receiver.borrow(), expected);
    // The next run starts from nothing.
    upstream
        .api
        .update(|snapshot| snapshot.client_version = "1.0.3".into());
    let result = client.fetch().await;
    assert!(matches!(result, Err(Error::Snapshot)));
    assert_eq!(*receiver.borrow(), Progress::default());
}

#[tokio::test]
async fn the_exact_policy_logs_no_versions() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = updated_game(dir.path(), VersionPolicy::Exact).await;
    upstream
        .api
        .update(|snapshot| snapshot.client_version = "1.0.4".into());
    let capture = Capture::start();
    upstream.client().fetch().await.unwrap();
    assert!(!capture.events().is_empty());
    assert!(logged_versions(&capture).is_empty());
}

#[tokio::test]
async fn a_version_that_changes_during_the_download_ends_it() {
    for protocol in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let upstream = updated_game(dir.path(), VersionPolicy::AtLeast).await;
        let api = upstream.api.clone();
        upstream.cdn.on_request("sound", move || {
            api.update(|snapshot| {
                if protocol {
                    snapshot.protocol_version = "1.0.5".into();
                } else {
                    snapshot.client_version = "1.1.1".into();
                }
            });
        });
        let result = upstream.client().fetch().await;
        assert!(matches!(result, Err(Error::Snapshot)), "{protocol}");
        assert_eq!(upstream.downloads("sound"), 1);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn an_older_snapshot_never_reaches_the_cdn() {
    let dir = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = dir.path().into();
    upstream.config.version_policy = VersionPolicy::AtLeast;
    upstream.put_catalog(catalog());
    upstream
        .api
        .update(|snapshot| snapshot.client_version = "1.0.3".into());
    let result = upstream.client().fetch().await;
    assert!(matches!(result, Err(Error::Snapshot)));
    assert!(upstream.cdn.requests().is_empty());
}

#[test]
fn policies_are_exact_by_default_and_need_comparable_versions() {
    let document = |policy: &str| {
        let text = format!(
            "game_api_root: http://127.0.0.1:9999\ninternal_token_env: T\nenvironment: release\n\
             client_version: 1.0.4\noutput: out\n{policy}\
             cdn_roots:\n  https://static.example: {{username_env: U, credential_env: P}}\n"
        );
        yaml_serde::from_str::<Config>(&text)
    };
    assert_eq!(document("").unwrap().version_policy, VersionPolicy::Exact);
    let named = |name: &str| document(&format!("version_policy: {name}\n"));
    assert_eq!(named("exact").unwrap().version_policy, VersionPolicy::Exact);
    let at_least = named("at_least").unwrap();
    assert_eq!(at_least.version_policy, VersionPolicy::AtLeast);
    at_least.validate().unwrap();
    for unknown in ["any", "AtLeast", "''"] {
        assert!(named(unknown).is_err(), "{unknown}");
    }

    for (client, protocol, comparable) in [
        ("1.0.4", None, true),
        ("1.0.4-beta", None, false),
        ("1.0.4", Some("next"), false),
    ] {
        let mut cfg = config();
        cfg.client_version = client.into();
        cfg.protocol_version = protocol.map(Into::into);
        assert!(cfg.validate().is_ok(), "{client} {protocol:?}");
        cfg.version_policy = VersionPolicy::AtLeast;
        assert_eq!(cfg.validate().is_ok(), comparable, "{client} {protocol:?}");
    }
    let mut global = global_config(Region::Kr, "https://cdn.example/prod/kr_fixture");
    global.version_policy = VersionPolicy::AtLeast;
    global.validate().unwrap();
    assert_eq!(global.expected().version_policy, VersionPolicy::AtLeast);
}
