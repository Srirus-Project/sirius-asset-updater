//! Fake Game API and CDN on one loopback listener, in the JP and the Global layout.
use crate::{
    assets,
    test_support::fixtures,
    tests::{global_snapshot, snapshot, GLOBAL_BASE_HASH},
    CatalogClient, CdnAuth, CdnAuthorization, Config, SnapshotResponse,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use chrono::Utc;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(in crate::tests) type FixtureAssets = Arc<Mutex<BTreeMap<String, (StatusCode, Vec<u8>)>>>;

#[derive(Clone)]
pub(in crate::tests) struct Fixture {
    pub(super) snapshot: Arc<Mutex<String>>,
    pub(super) seen: Arc<Mutex<Vec<(String, String)>>>,
    catalog: Vec<u8>,
    status: StatusCode,
    delay: Duration,
    pub(in crate::tests) assets: FixtureAssets,
    pub(super) after_asset_snapshot: Arc<Mutex<Option<String>>>,
    pub(super) system_response: Arc<Mutex<String>>,
    pub(super) system_failures: Arc<Mutex<usize>>,
    pub(super) stalled_assets: Arc<Mutex<std::collections::BTreeSet<String>>>,
    pub(super) asset_gate: Arc<Mutex<Option<Arc<tokio::sync::Barrier>>>>,
}

pub(in crate::tests) async fn serve(
    mut cfg: Config,
    status: StatusCode,
    catalog: Vec<u8>,
    delay: Duration,
) -> (CatalogClient, Fixture, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let id = uuid::Uuid::new_v4().simple().to_string();
    let token = format!("TEST_TOKEN_{id}");
    let user = format!("TEST_USER_{id}");
    let pass = format!("TEST_PASS_{id}");
    std::env::set_var(&token, "internal-fixture");
    std::env::set_var(&user, "username");
    std::env::set_var(&pass, "cdn-fixture");
    cfg.game_api_root = root.clone();
    cfg.internal_token_env = token;
    cfg.cdn_roots = BTreeMap::from([(
        root.clone(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: user,
            credential_env: pass.clone(),
        },
    )]);
    let mut snap = snapshot();
    snap.snapshot.effective_cdn_root = root;
    snap.snapshot.credential_ref = pass;
    let fixture = Fixture {
        snapshot: Arc::new(Mutex::new(sonic_rs::to_string(&snap).unwrap())),
        seen: Arc::new(Mutex::new(Vec::new())),
        catalog,
        status,
        delay,
        assets: Arc::new(Mutex::new(BTreeMap::new())),
        after_asset_snapshot: Arc::new(Mutex::new(None)),
        system_response: Arc::new(Mutex::new(r#"{"status":"available"}"#.into())),
        system_failures: Arc::new(Mutex::new(0)),
        stalled_assets: Arc::new(Mutex::new(std::collections::BTreeSet::new())),
        asset_gate: Arc::new(Mutex::new(None)),
    };
    let app = Router::new()
        .route(
            if cfg.regional_routes {
                "/api/v1/jp/system"
            } else {
                "/api/v1/system"
            },
            get(|State(f): State<Fixture>, headers: HeaderMap| async move {
                f.seen.lock().unwrap().push((
                    "system".into(),
                    headers["authorization"].to_str().unwrap().into(),
                ));
                {
                    let mut failures = f.system_failures.lock().unwrap();
                    if *failures > 0 {
                        *failures -= 1;
                        return (StatusCode::BAD_GATEWAY, "temporary").into_response();
                    }
                }
                let body = f.system_response.lock().unwrap().clone();
                if body == r#"{"status":"available"}"# {
                    let mut snapshot: SnapshotResponse =
                        sonic_rs::from_str(&f.snapshot.lock().unwrap()).unwrap();
                    snapshot.snapshot.observed_at = Utc::now();
                    snapshot.stale = false;
                    *f.snapshot.lock().unwrap() = sonic_rs::to_string(&snapshot).unwrap();
                }
                body.into_response()
            }),
        )
        .route(
            if cfg.regional_routes {
                "/internal/v1/jp/resources/snapshot"
            } else {
                "/internal/v1/resources/snapshot"
            },
            get(|State(f): State<Fixture>, headers: HeaderMap| async move {
                f.seen.lock().unwrap().push((
                    "snapshot".into(),
                    headers["authorization"].to_str().unwrap().into(),
                ));
                f.snapshot.lock().unwrap().clone()
            }),
        )
        .route(
            "/asset/r1/iOS/h1/catalog_main.bin",
            get(|State(f): State<Fixture>, headers: HeaderMap| async move {
                assert_eq!(
                    headers["user-agent"],
                    concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"))
                );
                f.seen.lock().unwrap().push((
                    "catalog".into(),
                    headers["authorization"].to_str().unwrap().into(),
                ));
                tokio::time::sleep(f.delay).await;
                if f.status.is_redirection() {
                    return (
                        f.status,
                        [("location", "http://127.0.0.1:1/credential-leak")],
                        "redirect",
                    )
                        .into_response();
                }
                (f.status, f.catalog).into_response()
            }),
        )
        .route(
            "/asset/r1/iOS/h1/{*path}",
            get(
                |State(f): State<Fixture>,
                 axum::extract::Path(path): axum::extract::Path<String>,
                 headers: HeaderMap| async move {
                    f.seen.lock().unwrap().push((
                        path.clone(),
                        headers["authorization"].to_str().unwrap().into(),
                    ));
                    let gate = f.asset_gate.lock().unwrap().clone();
                    if let Some(gate) = gate {
                        gate.wait().await;
                    }
                    if let Some(next) = f.after_asset_snapshot.lock().unwrap().take() {
                        *f.snapshot.lock().unwrap() = next;
                    }
                    let (status, bytes) = f
                        .assets
                        .lock()
                        .unwrap()
                        .get(&path)
                        .cloned()
                        .unwrap_or((StatusCode::NOT_FOUND, Vec::new()));
                    if f.stalled_assets.lock().unwrap().contains(&path) {
                        use futures_util::StreamExt;
                        let stream =
                            futures_util::stream::once(
                                async move { Ok::<_, std::io::Error>(bytes) },
                            )
                            .chain(futures_util::stream::pending());
                        return axum::response::Response::builder()
                            .status(status)
                            .body(axum::body::Body::from_stream(stream))
                            .unwrap();
                    }
                    (status, bytes).into_response()
                },
            ),
        )
        .with_state(fixture.clone());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // Only this test-only constructor allows local plaintext CDN fixtures.
    (CatalogClient::build(cfg).unwrap(), fixture, task)
}

pub(in crate::tests) fn enable_assets(cfg: &mut Config, decrypt: bool) {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let key = format!("BUNDLE_KEY_{id}");
    let seed = format!("BUNDLE_SEED_{id}");
    std::env::set_var(&key, "000102030405060708090a0b0c0d0e0f");
    std::env::set_var(&seed, "1011121314151617");
    cfg.assets = Some(assets::AssetConfig {
        selection: Default::default(),
        concurrency: 1,
        cache_directory: None,
        max_file_bytes: 1024 * 1024,
        max_total_bytes: 4 * 1024 * 1024,
        decrypt: decrypt.then_some(assets::DecryptConfig {
            key_hex_env: key,
            nonce_seed_hex_env: seed,
        }),
    });
}

pub(super) fn enable_refresh(cfg: &mut Config) {
    let name = format!("REFRESH_TOKEN_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&name, "api-fixture");
    cfg.refresh_token_env = Some(name);
}

pub(in crate::tests) type GlobalFiles = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

pub(in crate::tests) type GlobalSeen = Arc<Mutex<Vec<(String, Option<String>)>>>;

pub(in crate::tests) type GlobalReplacement = Arc<Mutex<Option<(String, Vec<u8>)>>>;

#[derive(Clone)]
pub(in crate::tests) struct GlobalCdn {
    snapshot: Arc<Mutex<SnapshotResponse>>,
    pub(in crate::tests) files: GlobalFiles,
    /// (path, Authorization header if any) for every CDN request.
    pub(in crate::tests) seen: GlobalSeen,
    /// Replaces one file after the first catalog `.bin` response (same-version replacement).
    pub(super) after_catalog: GlobalReplacement,
}

pub(in crate::tests) async fn serve_global(
    mut cfg: Config,
    catalogs: &[(&str, Vec<u8>)],
) -> (CatalogClient, GlobalCdn, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let token = format!("TEST_TOKEN_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token, "internal-fixture");
    cfg.game_api_root = root.clone();
    cfg.internal_token_env = token;
    let auth = cfg.cdn_roots.values().next().unwrap().clone();
    cfg.cdn_roots = BTreeMap::from([(root.clone(), auth)]);
    let mut files = BTreeMap::from([
        (
            "catalog_1.0.0.104.hash".to_string(),
            format!("{GLOBAL_BASE_HASH}\n").into_bytes(),
        ),
        (
            "fixture.bundle".to_string(),
            fixtures::BUNDLE_PREFIX.to_vec(),
        ),
        ("sound.acb".to_string(), b"@UTFsynthetic".to_vec()),
        ("plain.bundle".to_string(), b"UnityFS\0plain".to_vec()),
    ]);
    for (name, bytes) in catalogs {
        files.insert((*name).into(), bytes.clone());
    }
    let cdn = GlobalCdn {
        snapshot: Arc::new(Mutex::new(global_snapshot(cfg.region, &root))),
        files: Arc::new(Mutex::new(files)),
        seen: Arc::new(Mutex::new(Vec::new())),
        after_catalog: Arc::new(Mutex::new(None)),
    };
    let app = Router::new()
        .route(
            "/internal/v1/resources/snapshot",
            get(|State(f): State<GlobalCdn>| async move {
                let mut snapshot = f.snapshot.lock().unwrap().clone();
                snapshot.snapshot.observed_at = Utc::now();
                sonic_rs::to_string(&snapshot).unwrap()
            }),
        )
        .route(
            "/asset/Android/{*path}",
            get(
                |State(f): State<GlobalCdn>,
                 axum::extract::Path(path): axum::extract::Path<String>,
                 headers: HeaderMap| async move {
                    f.seen.lock().unwrap().push((
                        path.clone(),
                        headers
                            .get("authorization")
                            .map(|v| v.to_str().unwrap().to_owned()),
                    ));
                    let body = f.files.lock().unwrap().get(&path).cloned();
                    if path.ends_with(".bin") {
                        if let Some((name, bytes)) = f.after_catalog.lock().unwrap().take() {
                            f.files.lock().unwrap().insert(name, bytes);
                        }
                    }
                    match body {
                        Some(bytes) => (StatusCode::OK, bytes).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                },
            ),
        )
        .with_state(cdn.clone());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (CatalogClient::build(cfg).unwrap(), cdn, task)
}
