//! Retry counts, deadlines, the service-wide download gate and the CDN's HTTP policy.
use super::{
    config,
    upstream::{Upstream, IDENTITY},
};
use crate::{
    network::{AssetHttpVersion, Network},
    proxy, CatalogClient,
};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{
    catalog::{catalog, catalog_fixture, CRI_PROVIDER},
    fixtures,
    http::{Request, Response, Server},
    log::Capture,
};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

#[tokio::test]
async fn every_request_names_the_program_and_its_version() {
    let output = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.path().into();
    upstream.enable_refresh();
    upstream.enable_assets(false);
    upstream.put_catalog(catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    ));
    upstream.cdn.put("sound", "@UTFfixture");
    upstream.client().fetch().await.unwrap();
    let requests = [upstream.api.requests(), upstream.cdn.requests()].concat();
    assert_eq!(requests.len(), 6);
    for request in requests {
        let user_agent = request.header("user-agent");
        assert_eq!(user_agent, Some("fixture-updater/7.8.9"));
    }
}

#[tokio::test]
async fn configured_download_retry_counts_apply_to_catalog_assets_and_snapshot() {
    for (status, attempts) in [(503, 2), (403, 1)] {
        for asset_stage in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let mut upstream = Upstream::start(Region::Jp).await;
            upstream.config.output = root.path().into();
            let network = &mut upstream.config.network;
            network.catalog_retry.attempts = 2;
            network.catalog_retry.delay_ms = 1;
            network.asset_retry.attempts = 2;
            network.asset_retry.delay_ms = 1;
            if asset_stage {
                upstream.enable_assets(false);
                upstream.put_catalog(catalog_fixture(
                    &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
                    false,
                ));
                upstream.cdn.answer("sound", status, "");
            } else {
                upstream.cdn.answer("catalog_main.bin", status, catalog());
            }
            let result = upstream.client().fetch().await;
            assert!(matches!(result, Err(Error::Status(code)) if code == status));
            let path = if asset_stage {
                "sound"
            } else {
                "catalog_main.bin"
            };
            assert_eq!(upstream.downloads(path), attempts);
            assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.network.snapshot_retry.attempts = 2;
    upstream.config.network.snapshot_retry.delay_ms = 1;
    upstream.enable_refresh();
    upstream.api.fail_status(10);
    let result = upstream.client().probe().await;
    assert!(matches!(result, Err(Error::Status(502))));
    assert_eq!(upstream.api_calls(), ["system", "system"]);
}

/// One line for each attempt says what failed. Only the last one of a snapshot is left to the caller.
#[tokio::test]
async fn failed_attempts_are_logged_for_every_kind_of_request() {
    async fn logged(upstream: &mut Upstream) -> Vec<(String, String, String)> {
        let root = tempfile::tempdir().unwrap();
        upstream.config.output = root.path().into();
        let network = &mut upstream.config.network;
        for retry in [
            &mut network.snapshot_retry,
            &mut network.catalog_retry,
            &mut network.asset_retry,
        ] {
            (retry.attempts, retry.delay_ms) = (2, 1);
        }
        let capture = Capture::start();
        assert!(upstream.client().fetch().await.is_err());
        let failed = capture.events().into_iter().filter_map(|event| {
            let field = |name: &str| event.fields.get(name).cloned();
            let failed = (field("stage")?, field("attempt")?, field("error_code")?);
            Some(failed)
        });
        failed.collect()
    }
    let twice = |stage: &str| {
        ["1", "2"].map(|attempt| (stage.into(), attempt.into(), "upstream_http_status".into()))
    };
    let mut upstream = Upstream::start(Region::En).await;
    upstream.put_catalog(catalog());
    let hash = "catalog_1.0.0.104.hash";
    upstream.cdn.answer(hash, 503, "");
    let expected = twice("catalog_hash_attempt_failed");
    assert_eq!(logged(&mut upstream).await, expected);
    assert_eq!(upstream.downloads(hash), 2);

    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.cdn.answer("catalog_main.bin", 503, catalog());
    let expected = twice("catalog_attempt_failed");
    assert_eq!(logged(&mut upstream).await, expected);
    upstream.enable_assets(false);
    upstream.put_catalog(catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    ));
    upstream.cdn.answer("sound", 503, "");
    let expected = twice("asset_attempt_failed");
    assert_eq!(logged(&mut upstream).await, expected);
    upstream.enable_refresh();
    upstream.api.fail_status(2);
    let expected = &twice("snapshot_retry")[..1];
    assert_eq!(logged(&mut upstream).await, expected);
}

#[tokio::test]
async fn configured_download_timeout_and_cancelled_backoff_leave_no_publication() {
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = root.path().into();
    upstream.config.network.download_timeout_ms = 100;
    upstream.config.network.catalog_retry.attempts = 1;
    upstream.put_catalog(catalog());
    let delay = Duration::from_secs(2);
    upstream.cdn.delay("catalog_main.bin", delay);
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), upstream.client().fetch())
            .await
            .unwrap(),
        Err(Error::Transport)
    ));
    assert_eq!(upstream.downloads("catalog_main.bin"), 1);
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);

    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = root.path().into();
    upstream.config.network.catalog_retry.delay_ms = 5000;
    upstream.cdn.answer("catalog_main.bin", 503, catalog());
    let client = upstream.client();
    let job = tokio::spawn(async move { client.fetch().await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while upstream.downloads("catalog_main.bin") == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    job.abort();
    assert!(job.await.unwrap_err().is_cancelled());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn service_download_budget_bounds_clients_and_recovers_after_cancellation() {
    async fn catalog(client: CatalogClient, url: String, path: &Path) -> Result<(), Error> {
        let credentials = Some(("synthetic".into(), "synthetic".into()));
        let catalog = client.download_catalog_once(&url, &credentials, path);
        catalog.await.map(drop)
    }
    let replies = Arc::new(Semaphore::new(0));
    let release = replies.clone();
    let server = Server::start(move |_: Request| {
        let release = release.clone();
        async move {
            release.acquire().await.unwrap().forget();
            Response::new(200, vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 1])
        }
    })
    .await;
    let calls = || server.requests().len();
    let url = format!("{}/catalog", server.origin());
    let gate = Arc::new(Semaphore::new(1));
    let client = |timeout_ms: Option<u64>| {
        let mut cfg = config();
        if let Some(timeout_ms) = timeout_ms {
            cfg.network.download_timeout_ms = timeout_ms;
        }
        let mut client = CatalogClient::build(cfg, IDENTITY).unwrap();
        client.set_service_download_gate(gate.clone());
        client
    };
    let root = tempfile::tempdir().unwrap();
    let start = |name: &str| {
        let (client, url, path) = (client(None), url.clone(), root.path().join(name));
        tokio::spawn(async move { catalog(client, url, &path).await })
    };
    let first = start("first");
    tokio::time::timeout(Duration::from_secs(2), async {
        while calls() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let second = start("second");
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(calls(), 1);
    assert_eq!(gate.available_permits(), 0);
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    replies.add_permits(2);
    second.await.unwrap().unwrap();
    assert_eq!(calls(), 2);
    assert_eq!(gate.available_permits(), 1);
    let held = gate.clone().acquire_owned().await.unwrap();
    let path = root.path().join("blocked");
    let result = catalog(client(Some(100)), url.clone(), &path).await;
    assert!(matches!(result, Err(Error::Transport)));
    assert_eq!(calls(), 2);
    assert!(!path.exists());
    drop(held);
    assert_eq!(gate.available_permits(), 1);
}

#[tokio::test]
async fn cdn_http_policy_negotiates_tls_and_preserves_origin_auth_and_redirect_policy() {
    assert_eq!(
        Network::default().asset_http_version,
        AssetHttpVersion::Auto
    );
    for invalid in ["http2", "h2c", "legacy"] {
        assert!(
            yaml_serde::from_str::<Network>(&format!("asset_http_version: {invalid}")).is_err()
        );
    }
    let server = Server::start_tls(|request: Request| async move {
        match request.path.as_str() {
            "/resource" => Response::new(200, request.version),
            "/redirect" => Response::new(302, "").header("location", "/resource"),
            _ => Response::new(404, ""),
        }
    })
    .await;
    let origin = server.origin();
    let certificate = reqwest::Certificate::from_pem(fixtures::LISTENER_CERT).unwrap();
    for (policy, expected) in [
        ("auto", reqwest::Version::HTTP_2),
        ("http1", reqwest::Version::HTTP_11),
    ] {
        let network: Network =
            yaml_serde::from_str(&format!("asset_http_version: {policy}")).unwrap();
        let client = proxy::cdn_builder(&network, IDENTITY)
            .unwrap()
            .tls_certs_only([certificate.clone()])
            .build()
            .unwrap();
        let get = |path| {
            let request = client.get(format!("{origin}/{path}"));
            request.basic_auth("synthetic", Some("cdn")).send()
        };
        let response = get("resource").await.unwrap();
        assert_eq!(response.version(), expected);
        assert_eq!(response.text().await.unwrap(), format!("{expected:?}"));
        assert_eq!(get("redirect").await.unwrap().status(), 302);
    }
    // One request each: a redirect leads to no other request.
    assert_eq!(server.requests().len(), 4);
    for request in server.requests() {
        let origin = request.header("authorization");
        assert_eq!(origin, Some("Basic c3ludGhldGljOmNkbg=="));
        assert_eq!(request.header("proxy-authorization"), None);
    }
    // Test trust is injected into this fixture only; production still rejects this private CA.
    let client = proxy::cdn_builder(&Network::default(), IDENTITY)
        .unwrap()
        .build()
        .unwrap();
    assert!(client
        .get(format!("{origin}/resource"))
        .send()
        .await
        .is_err());
}
