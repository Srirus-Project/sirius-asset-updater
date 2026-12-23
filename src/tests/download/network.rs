//! Retry counts, deadlines, the service-wide download gate and the CDN's HTTP policy.
use super::upstream::{enable_assets, serve};
use crate::{
    test_support::{
        catalog::{catalog, catalog_fixture, CRI_PROVIDER},
        fixtures,
    },
    tests::{config, listener::listener_tls_config},
    CatalogClient, Error,
};
use axum::{http::StatusCode, routing::get, Router};
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn configured_download_retry_counts_apply_to_catalog_assets_and_snapshot() {
    for (status, attempts) in [
        (StatusCode::SERVICE_UNAVAILABLE, 2),
        (StatusCode::FORBIDDEN, 1),
    ] {
        for asset_stage in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let mut cfg = config();
            cfg.output = root.path().into();
            cfg.network.catalog_retry.attempts = 2;
            cfg.network.catalog_retry.delay_ms = 1;
            cfg.network.asset_retry.attempts = 2;
            cfg.network.asset_retry.delay_ms = 1;
            let bytes = if asset_stage {
                enable_assets(&mut cfg, false);
                catalog_fixture(
                    &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
                    false,
                )
            } else {
                catalog()
            };
            let (client, f, server) = serve(
                cfg,
                if asset_stage { StatusCode::OK } else { status },
                bytes,
                Duration::ZERO,
            )
            .await;
            if asset_stage {
                f.assets
                    .lock()
                    .unwrap()
                    .insert("sound".into(), (status, vec![]));
            }
            assert!(matches!(client.fetch().await, Err(Error::Status(_))));
            let path = if asset_stage { "sound" } else { "catalog" };
            assert_eq!(
                f.seen
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(p, _)| p == path)
                    .count(),
                attempts
            );
            assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
            server.abort();
        }
    }
    let mut cfg = config();
    cfg.network.snapshot_retry.attempts = 2;
    cfg.network.snapshot_retry.delay_ms = 1;
    let env = format!("SIRIUS_RETRY_REFRESH_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, "refresh-fixture");
    cfg.refresh_token_env = Some(env);
    let (client, f, server) = serve(cfg, StatusCode::OK, vec![], Duration::ZERO).await;
    *f.system_failures.lock().unwrap() = 10;
    assert!(matches!(client.probe().await, Err(Error::Status(502))));
    assert_eq!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "system")
            .count(),
        2
    );
    server.abort();
}

#[tokio::test]
async fn configured_download_timeout_and_cancelled_backoff_leave_no_publication() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = root.path().into();
    cfg.network.download_timeout_ms = 100;
    cfg.network.catalog_retry.attempts = 1;
    let (client, f, server) = serve(cfg, StatusCode::OK, catalog(), Duration::from_secs(2)).await;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), client.fetch())
            .await
            .unwrap(),
        Err(Error::Transport)
    ));
    assert_eq!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "catalog")
            .count(),
        1
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    server.abort();
    let mut cfg = config();
    cfg.output = root.path().into();
    cfg.network.catalog_retry.delay_ms = 5000;
    let (client, f, server) = serve(
        cfg,
        StatusCode::SERVICE_UNAVAILABLE,
        catalog(),
        Duration::ZERO,
    )
    .await;
    let job = tokio::spawn(async move { client.fetch().await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while f.seen.lock().unwrap().iter().all(|(p, _)| p != "catalog") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    job.abort();
    assert!(job.await.unwrap_err().is_cancelled());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    server.abort();
}

#[tokio::test]
async fn service_download_budget_bounds_clients_and_recovers_after_cancellation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let replies = Arc::new(tokio::sync::Semaphore::new(0));
    let count = calls.clone();
    let release = replies.clone();
    let app = Router::new().fallback(get(move || {
        let count = count.clone();
        let release = release.clone();
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            release.acquire().await.unwrap().forget();
            [0x42_u8, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 1].to_vec()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/catalog", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let root = tempfile::tempdir().unwrap();
    let mut first = CatalogClient::build(config()).unwrap();
    first.set_service_download_gate(gate.clone());
    let mut second = CatalogClient::build(config()).unwrap();
    second.set_service_download_gate(gate.clone());
    let first_url = url.clone();
    let first_path = root.path().join("first");
    let first = tokio::spawn(async move {
        first
            .download_catalog_once(
                &first_url,
                &Some(("synthetic".into(), "synthetic".into())),
                &first_path,
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let second_url = url.clone();
    let second_path = root.path().join("second");
    let second = tokio::spawn(async move {
        second
            .download_catalog_once(
                &second_url,
                &Some(("synthetic".into(), "synthetic".into())),
                &second_path,
            )
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(gate.available_permits(), 0);
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    replies.add_permits(2);
    second.await.unwrap().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(gate.available_permits(), 1);
    let held = gate.clone().acquire_owned().await.unwrap();
    let mut cfg = config();
    cfg.network.download_timeout_ms = 100;
    let mut blocked = CatalogClient::build(cfg).unwrap();
    blocked.set_service_download_gate(gate.clone());
    let result = blocked
        .download_catalog_once(
            &url,
            &Some(("synthetic".into(), "synthetic".into())),
            &root.path().join("blocked"),
        )
        .await;
    assert!(matches!(result, Err(Error::Transport)));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(!root.path().join("blocked").exists());
    drop(held);
    assert_eq!(gate.available_permits(), 1);
    server.abort();
}

#[tokio::test]
async fn cdn_http_policy_negotiates_tls_and_preserves_origin_auth_and_redirect_policy() {
    use crate::network::{AssetHttpVersion, Network};
    assert_eq!(
        Network::default().asset_http_version,
        AssetHttpVersion::Auto
    );
    for invalid in ["http2", "h2c", "legacy"] {
        assert!(
            yaml_serde::from_str::<Network>(&format!("asset_http_version: {invalid}")).is_err()
        );
    }
    let root = tempfile::tempdir().unwrap();
    let tls = listener_tls_config(root.path()).load().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = axum::Router::new()
        .route(
            "/resource",
            axum::routing::get(|request: axum::extract::Request| async move {
                assert_eq!(
                    request.headers()["authorization"],
                    "Basic c3ludGhldGljOmNkbg=="
                );
                assert!(!request.headers().contains_key("proxy-authorization"));
                format!("{:?}", request.version())
            }),
        )
        .route(
            "/redirect",
            axum::routing::get(|| async { (StatusCode::FOUND, [("location", "/resource")]) }),
        );
    let (stop, signal) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(crate::server::serve(listener, router, Some(tls), async {
        let _ = signal.await;
    }));
    let certificate = reqwest::Certificate::from_pem(fixtures::LISTENER_CERT).unwrap();
    for (policy, expected) in [
        ("auto", reqwest::Version::HTTP_2),
        ("http1", reqwest::Version::HTTP_11),
    ] {
        let network: Network =
            yaml_serde::from_str(&format!("asset_http_version: {policy}")).unwrap();
        let client = crate::proxy::cdn_builder(&network)
            .unwrap()
            .tls_certs_only([certificate.clone()])
            .build()
            .unwrap();
        let response = client
            .get(format!("https://{address}/resource"))
            .basic_auth("synthetic", Some("cdn"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.version(), expected);
        assert_eq!(response.text().await.unwrap(), format!("{expected:?}"));
        let response = client
            .get(format!("https://{address}/redirect"))
            .basic_auth("synthetic", Some("cdn"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
    }
    // Test trust is injected into this fixture only; production still rejects this private CA.
    let network = Network::default();
    let client = crate::proxy::cdn_builder(&network)
        .unwrap()
        .build()
        .unwrap();
    assert!(client
        .get(format!("https://{address}/resource"))
        .send()
        .await
        .is_err());
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}
