//! Snapshot refresh and probe: token scopes, maintenance and bounded retries.
use super::upstream::{enable_assets, enable_refresh, serve};
use crate::{tests::config, Error};
use axum::http::StatusCode;
use sirius_asset_catalog::SnapshotResponse;
use sirius_asset_testkit::catalog::{catalog, catalog_fixture, CRI_PROVIDER};
use std::time::Duration;

#[tokio::test]
async fn refresh_renews_stale_snapshots_and_keeps_three_credential_scopes_separate() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    enable_refresh(&mut cfg);
    enable_assets(&mut cfg, false);
    let catalog = catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    let mut stale: SnapshotResponse = sonic_rs::from_str(&f.snapshot.lock().unwrap()).unwrap();
    stale.snapshot.observed_at -= chrono::Duration::minutes(10);
    stale.stale = true;
    *f.snapshot.lock().unwrap() = sonic_rs::to_string(&stale).unwrap();
    // Model an expired server observation at publication too.
    *f.after_asset_snapshot.lock().unwrap() = Some(sonic_rs::to_string(&stale).unwrap());
    f.assets
        .lock()
        .unwrap()
        .insert("sound".into(), (StatusCode::OK, b"@UTFfixture".to_vec()));
    assert!(client.fetch().await.unwrap().join("receipt.json").exists());
    let seen = f.seen.lock().unwrap();
    assert_eq!(seen.iter().filter(|(p, _)| p == "system").count(), 2);
    for (path, auth) in seen.iter() {
        assert_eq!(
            auth,
            match path.as_str() {
                "system" => "Bearer api-fixture",
                "snapshot" => "Bearer internal-fixture",
                _ => "Basic dXNlcm5hbWU6Y2RuLWZpeHR1cmU=",
            }
        );
    }
    server.abort();
}

#[tokio::test]
async fn maintenance_or_invalid_refresh_never_reaches_cdn() {
    for response in [
        r#"{"status":"unavailable"}"#.to_owned(),
        "not json".into(),
        "x".repeat(65537),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        enable_refresh(&mut cfg);
        let (client, f, server) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
        *f.system_response.lock().unwrap() = response;
        assert!(client.fetch().await.is_err());
        assert_eq!(f.seen.lock().unwrap().len(), 1);
        assert_eq!(f.seen.lock().unwrap()[0].0, "system");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        server.abort();
    }
}

#[tokio::test]
async fn probe_reads_game_api_without_catalog_or_asset_requests() {
    let mut cfg = config();
    enable_refresh(&mut cfg);
    let (client, f, server) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let result = client.probe().await.unwrap();
    assert_eq!(result.snapshot.resource_version, "r1");
    assert_eq!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.clone())
            .collect::<Vec<_>>(),
        ["system", "snapshot"]
    );
    server.abort();
}

#[tokio::test]
async fn transient_snapshot_failures_retry_with_a_fixed_bound() {
    for failures in [2, 3] {
        let mut cfg = config();
        let token = format!("REFRESH_RETRY_{}", uuid::Uuid::new_v4().simple());
        std::env::set_var(&token, "api-refresh");
        cfg.refresh_token_env = Some(token);
        let (client, fixture, server) = serve(cfg, StatusCode::OK, vec![], Duration::ZERO).await;
        *fixture.system_failures.lock().unwrap() = failures;
        let result = client.probe().await;
        if failures == 2 {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::Status(502))));
        }
        let seen = fixture.seen.lock().unwrap();
        assert_eq!(seen.iter().filter(|(path, _)| path == "system").count(), 3);
        assert!(!seen.iter().any(|(path, _)| path == "catalog"));
        server.abort();
    }
}

#[tokio::test]
async fn regional_proxy_refresh_and_snapshot_keep_token_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    cfg.regional_routes = true;
    let token = format!("SIRIUS_REGIONAL_REFRESH_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token, "regional-public-token");
    cfg.refresh_token_env = Some(token);
    let (client, fixture, server) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let output = client.fetch().await.unwrap();
    assert!(output.join("receipt.json").is_file());
    let seen = fixture.seen.lock().unwrap();
    assert_eq!(
        seen[0],
        ("system".into(), "Bearer regional-public-token".into())
    );
    assert_eq!(
        seen[1],
        ("snapshot".into(), "Bearer internal-fixture".into())
    );
    assert_eq!(seen[2].0, "catalog");
    assert!(seen[2].1.starts_with("Basic "));
    server.abort();
}
