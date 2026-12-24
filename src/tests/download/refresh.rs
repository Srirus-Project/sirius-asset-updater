//! Snapshot refresh and probe: token scopes, maintenance and bounded retries.
use super::upstream::{Upstream, API, BASIC, INTERNAL};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::catalog::{catalog, catalog_fixture, CRI_PROVIDER};

#[tokio::test]
async fn refresh_renews_stale_snapshots_and_keeps_three_credential_scopes_separate() {
    let dir = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = dir.path().into();
    upstream.enable_refresh();
    upstream.enable_assets(false);
    upstream.put_catalog(catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    ));
    upstream.cdn.put("sound", "@UTFfixture");
    upstream.api.expire();
    // Model an expired server observation at publication too.
    let api = upstream.api.clone();
    upstream.cdn.on_request("sound", move || api.expire());
    let output = upstream.client().fetch().await.unwrap();
    assert!(output.join("receipt.json").exists());
    let calls = upstream.api_calls();
    assert_eq!(calls, ["system", "snapshot", "system", "snapshot"]);
    assert_eq!(upstream.cdn.requested(), ["catalog_main.bin", "sound"]);
    upstream.check_scopes();
}

#[tokio::test]
async fn maintenance_or_invalid_refresh_never_reaches_cdn() {
    for response in [
        r#"{"status":"unavailable"}"#.to_owned(),
        "not json".into(),
        "x".repeat(65537),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut upstream = Upstream::start(Region::Jp).await;
        upstream.config.output = dir.path().into();
        upstream.enable_refresh();
        upstream.put_catalog(catalog());
        upstream.api.set_status(&response);
        assert!(upstream.client().fetch().await.is_err());
        assert_eq!(upstream.api_calls(), ["system"]);
        assert!(upstream.cdn.requests().is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn probe_reads_game_api_without_catalog_or_asset_requests() {
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.enable_refresh();
    upstream.put_catalog(catalog());
    let result = upstream.client().probe().await.unwrap();
    assert_eq!(result.snapshot.resource_version, "r1");
    assert_eq!(upstream.api_calls(), ["system", "snapshot"]);
    assert!(upstream.cdn.requests().is_empty());
}

#[tokio::test]
async fn transient_snapshot_failures_retry_with_a_fixed_bound() {
    for failures in [2, 3] {
        let mut upstream = Upstream::start(Region::Jp).await;
        upstream.enable_refresh();
        upstream.api.fail_status(failures);
        let result = upstream.client().probe().await;
        if failures == 2 {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::Status(502))));
        }
        let calls = upstream.api_calls();
        assert_eq!(calls.iter().filter(|call| *call == "system").count(), 3);
        assert!(upstream.cdn.requests().is_empty());
    }
}

#[tokio::test]
async fn regional_proxy_refresh_and_snapshot_keep_token_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start_regional(Region::Jp).await;
    upstream.config.output = dir.path().into();
    upstream.enable_refresh();
    upstream.put_catalog(catalog());
    let output = upstream.client().fetch().await.unwrap();
    assert!(output.join("receipt.json").is_file());
    let seen: Vec<_> = upstream
        .api
        .requests()
        .into_iter()
        .take(2)
        .map(|request| {
            let token = request.header("authorization").unwrap().to_owned();
            (request.path, token)
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("/api/v1/jp/system".into(), API.into()),
            ("/internal/v1/jp/resources/snapshot".into(), INTERNAL.into())
        ]
    );
    let catalog = &upstream.cdn.requests()[0];
    assert!(catalog.path.ends_with("/catalog_main.bin"));
    assert_eq!(catalog.header("authorization"), Some(BASIC));
}
