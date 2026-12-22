use super::*;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use std::sync::{Arc, Mutex};
fn config() -> Config {
    Config {
        logging: None,
        region: region::Region::Jp,
        platform: None,
        protocol_version: None,
        game_api_root: "http://127.0.0.1:9999".into(),
        network: Default::default(),
        regional_routes: false,
        internal_token_env: "TOKEN".into(),
        refresh_token_env: None,
        environment: "release".into(),
        client_version: "1.0.4".into(),
        output: PathBuf::from("unused"),
        assets: None,
        catalog_locale: None,
        cdn_roots: BTreeMap::from([(
            "https://static.example".into(),
            CdnAuth {
                authorization: CdnAuthorization::Basic,
                username_env: "USER".into(),
                credential_env: "PASSWORD".into(),
            },
        )]),
    }
}
fn snapshot() -> SnapshotResponse {
    SnapshotResponse {
        stale: false,
        snapshot: Snapshot {
            region: Some(region::Region::Jp),
            schema_version: 2,
            environment: "release".into(),
            platform: "iOS".into(),
            client_version: "1.0.4".into(),
            protocol_version: "1.0.4".into(),
            master_version: Some("m1".into()),
            resource_version: "r1".into(),
            platform_hash: "h1".into(),
            effective_cdn_root: "https://static.example".into(),
            credential_ref: "PASSWORD".into(),
            observed_at: Utc::now(),
            source: "remote".into(),
            catalog_layout: None,
            catalog_url: None,
            bundle_base_url: None,
            cdn_authorization: None,
        },
    }
}
#[test]
fn snapshot_policy_rejects_stale_identity_paths_and_secret_substitution() {
    let cfg = config();
    let valid = snapshot();
    let now = Utc::now();
    assert_eq!(
        valid.catalog_url(&cfg, now).unwrap(),
        "https://static.example/asset/r1/iOS/h1/catalog_main.bin"
    );
    for case in 0..10 {
        let mut s = snapshot();
        s.snapshot.observed_at = now;
        match case {
            0 => s.stale = true,
            1 => s.snapshot.observed_at = now - chrono::Duration::seconds(301),
            2 => s.snapshot.observed_at = now + chrono::Duration::seconds(1),
            3 => s.snapshot.platform = "Android".into(),
            4 => s.snapshot.environment = "cbt".into(),
            5 => s.snapshot.resource_version = "../other".into(),
            6 => s.snapshot.effective_cdn_root = "https://evil.example".into(),
            7 => s.snapshot.credential_ref = "OTHER_SECRET".into(),
            // A regionless schema-1 snapshot is legacy JP 1.0.3 only.
            8 => {
                s.snapshot.schema_version = 1;
                s.snapshot.region = None;
            }
            _ => s.snapshot.source = "offline-bundled".into(),
        }
        assert!(s.catalog_url(&cfg, now).is_err(), "case {case}");
    }
    // Legacy API (schema 1, JP 1.0.3): accepted only when the profile pins 1.0.3.
    let mut legacy = snapshot();
    legacy.snapshot.schema_version = 1;
    legacy.snapshot.region = None;
    legacy.snapshot.client_version = "1.0.3".into();
    legacy.snapshot.protocol_version = "1.0.3".into();
    let mut pinned = config();
    pinned.client_version = "1.0.3".into();
    assert!(legacy.catalog_url(&pinned, now).is_err());
    pinned.protocol_version = Some("1.0.3".into());
    assert!(legacy.catalog_url(&pinned, now).is_ok());
    // The JP default protocol is 1.0.4 (API 1.3.2 and later).
    assert_eq!(cfg.protocol_version(), "1.0.4");
}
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
type FixtureAssets = Arc<Mutex<BTreeMap<String, (StatusCode, Vec<u8>)>>>;
#[derive(Clone)]
struct Fixture {
    snapshot: Arc<Mutex<String>>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    catalog: Vec<u8>,
    status: StatusCode,
    delay: Duration,
    assets: FixtureAssets,
    after_asset_snapshot: Arc<Mutex<Option<String>>>,
    system_response: Arc<Mutex<String>>,
    system_failures: Arc<Mutex<usize>>,
    stalled_assets: Arc<Mutex<std::collections::BTreeSet<String>>>,
    asset_gate: Arc<Mutex<Option<Arc<tokio::sync::Barrier>>>>,
}
async fn serve(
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
fn catalog() -> Vec<u8> {
    catalog_fixture(
        &[(
            "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    )
}
#[tokio::test]
async fn complete_flow_pins_version_isolates_auth_and_publishes_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, fixture, task) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let path = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("catalog_main.bin")).unwrap(),
        catalog()
    );
    let receipt = std::fs::read_to_string(path.join("receipt.json")).unwrap();
    let value: Receipt = sonic_rs::from_str(&receipt).unwrap();
    assert_eq!(value.sha256, hex::encode(Sha256::digest(catalog())));
    assert_eq!(value.snapshot.resource_version, "r1");
    assert!(!receipt.contains("cdn-fixture"));
    assert!(!receipt.contains("internal-fixture"));
    let seen = fixture.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].1, "Bearer internal-fixture");
    assert!(seen[1].1.starts_with("Basic "));
    assert!(!seen[1].1.contains("internal-fixture"));
    task.abort();
}
#[tokio::test]
async fn stale_snapshot_fails_before_cdn_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, fixture, task) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let mut snapshot: SnapshotResponse =
        sonic_rs::from_str(&fixture.snapshot.lock().unwrap()).unwrap();
    snapshot.stale = true;
    *fixture.snapshot.lock().unwrap() = sonic_rs::to_string(&snapshot).unwrap();
    assert!(matches!(client.fetch().await, Err(Error::Snapshot)));
    assert_eq!(fixture.seen.lock().unwrap().len(), 1);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    task.abort();
}
#[tokio::test]
async fn redirect_error_and_invalid_content_never_publish_or_replace_previous_output() {
    for (status, data) in [
        (StatusCode::FOUND, catalog()),
        (StatusCode::FORBIDDEN, catalog()),
        (StatusCode::OK, b"<html>error</html>".to_vec()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("previous"), "keep").unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        let (client, fixture, task) = serve(cfg, status, data, Duration::ZERO).await;
        assert!(client.fetch().await.is_err());
        assert_eq!(fixture.seen.lock().unwrap().len(), 2);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("previous")).unwrap(),
            "keep"
        );
        task.abort();
    }
}
#[tokio::test]
async fn canceled_download_does_not_publish() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, fixture, server) =
        serve(cfg, StatusCode::OK, catalog(), Duration::from_secs(60)).await;
    let job = tokio::spawn(async move { client.fetch().await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.seen.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    job.abort();
    let _ = job.await;
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    server.abort();
}

#[tokio::test]
#[ignore = "requires SIRIUS_CATALOG_SAMPLE pointing to a local binary catalog"]
async fn real_catalog_fixture_is_preserved_byte_for_byte() {
    let bytes =
        std::fs::read(std::env::var("SIRIUS_CATALOG_SAMPLE").expect("set SIRIUS_CATALOG_SAMPLE"))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, _, task) = serve(cfg, StatusCode::OK, bytes.clone(), Duration::ZERO).await;
    let output = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(output.join("catalog_main.bin")).unwrap(),
        bytes
    );
    task.abort();
}

fn catalog_fixture(entries: &[(&str, &str)], dependency: bool) -> Vec<u8> {
    fn data(bytes: &mut Vec<u8>, value: &[u8]) -> u32 {
        bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
        let offset = bytes.len() as u32;
        bytes.extend_from_slice(value);
        offset
    }
    let mut bytes = vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 0, 0, 0, 0];
    let mut locations = Vec::new();
    for (internal, provider) in entries {
        let name = data(&mut bytes, b"fixture");
        let path = data(&mut bytes, internal.as_bytes());
        let provider = data(&mut bytes, provider.as_bytes());
        let offset = bytes.len() as u32;
        locations.push(offset);
        for value in [name, path, provider, u32::MAX, 0, u32::MAX] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    if dependency && locations.len() > 1 {
        let array = data(&mut bytes, &locations[1].to_le_bytes());
        let offset = locations[0] as usize + 12;
        bytes[offset..offset + 4].copy_from_slice(&array.to_le_bytes());
    }
    let all: Vec<u8> = locations.iter().flat_map(|id| id.to_le_bytes()).collect();
    let ids = data(&mut bytes, &all);
    let mut entry = u32::MAX.to_le_bytes().to_vec();
    entry.extend_from_slice(&ids.to_le_bytes());
    let keys = data(&mut bytes, &entry);
    bytes[8..12].copy_from_slice(&keys.to_le_bytes());
    bytes
}
const CRYPT_PROVIDER: &str = "Fwk.Crypt.AssetBundleCryptProvider";
const UNITY_PROVIDER: &str = "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleProvider";
const CRI_PROVIDER: &str = "CriWare.Assets.CriResourceProvider";
#[test]
fn catalog_parser_preserves_dependencies_and_rejects_malformed_buffers() {
    use crate::catalog::Catalog;
    let bytes = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/a.bundle", CRYPT_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b.bundle", UNITY_PROVIDER),
        ],
        true,
    );
    let parsed = Catalog::parse(&bytes).unwrap();
    assert_eq!(parsed.locations.len(), 2);
    assert_eq!(parsed.locations[0].dependencies, [parsed.locations[1].id]);
    let plan = parsed
        .plan("https://static.example/asset/r1/iOS/h1")
        .unwrap();
    assert_eq!(plan.assets.len(), 2);
    assert_eq!(plan.assets[0].provider, assets::Provider::EncryptedBundle);
    for end in 0..bytes.len() {
        assert!(Catalog::parse(&bytes[..end]).is_err(), "truncated at {end}");
    }
    let mut invalid = bytes.clone();
    invalid[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Catalog::parse(&invalid).is_err());
    let offset = parsed.locations[0].id as usize;
    let mut cycle = bytes.clone();
    // Dynamic string node points to itself.
    let node = cycle.len() as u32;
    cycle.extend_from_slice(&u32::MAX.to_le_bytes());
    cycle.extend_from_slice(&node.to_le_bytes());
    cycle[offset + 4..offset + 8].copy_from_slice(&(node | 0x4000_0000).to_le_bytes());
    assert!(Catalog::parse(&cycle).is_err());
}
#[test]
fn provider_plan_rejects_cross_origin_paths_unknown_providers_and_conflicts() {
    use crate::catalog::Catalog;
    let root = "https://static.example/asset/r1/iOS/h1";
    for path in [
        "https://evil.example/a.bundle",
        "{Fwk.Resource.RemoteAssetDir}/../secret",
        "{Fwk.Resource.RemoteAssetDir}/%2e%2e/file",
        "{Fwk.Resource.RemoteAssetDir}//evil",
        "{Unknown}/asset",
        "{Fwk.Resource.RemoteAssetDir}/x?token=secret",
    ] {
        assert!(
            Catalog::parse(&catalog_fixture(&[(path, CRYPT_PROVIDER)], false))
                .unwrap()
                .plan(root)
                .is_err()
        );
    }
    for entries in [
        vec![("{Fwk.Resource.RemoteAssetDir}/a", "unknown.Provider")],
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/a", CRYPT_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
        ],
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a/b", CRI_PROVIDER),
        ],
    ] {
        assert!(Catalog::parse(&catalog_fixture(&entries, false))
            .unwrap()
            .plan(root)
            .is_err());
    }
    for entries in [
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/A", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
        ],
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/A", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a/b", CRI_PROVIDER),
        ],
    ] {
        assert!(Catalog::parse(&catalog_fixture(&entries, false))
            .unwrap()
            .plan(root)
            .is_err());
    }
    let local = Catalog::parse(&catalog_fixture(
        &[(
            "{UnityEngine.AddressableAssets.Addressables.RuntimePath}/iOS/local.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    ))
    .unwrap()
    .plan(root)
    .unwrap();
    assert!(local.assets.is_empty());
    assert_eq!(local.embedded_locations, 1);
}
#[test]
fn bundle_ctr_matches_independent_openssl_vector_and_preserves_tail() {
    let key = assets::BundleKey::from_hex("000102030405060708090a0b0c0d0e0f", "1011121314151617")
        .unwrap();
    let raw = include_bytes!("../tests/fixtures/bundle-prefix.bin");
    let mut expected: Vec<u8> = (0..raw.len()).map(|i| (i % 251) as u8).collect();
    expected[..8].copy_from_slice(b"UnityFS\0");
    for len in [8, 15, 16, 17, 16383, 16384, raw.len()] {
        let mut decoded = raw[..len].to_vec();
        key.decrypt_prefix(&mut decoded, "fixture.bundle").unwrap();
        assert_eq!(decoded, expected[..len]);
    }
    assert_eq!(raw[16384..], expected[16384..]);
    assert!(key
        .decrypt_prefix(&mut raw.to_vec(), "wrong.bundle")
        .is_err());
    assert!(key
        .decrypt_prefix(&mut raw.to_vec(), "../fixture.bundle")
        .is_err());
}
fn enable_assets(cfg: &mut Config, decrypt: bool) {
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
#[tokio::test]
async fn resource_update_downloads_by_provider_decrypts_and_pins_final_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    enable_assets(&mut cfg, true);
    let bytes = catalog_fixture(
        &[
            (
                "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
                CRYPT_PROVIDER,
            ),
            ("{Fwk.Resource.RemoteAssetDir}/plain.bundle", UNITY_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/sound.acb", CRI_PROVIDER),
        ],
        true,
    );
    let (client, fixture, task) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
    fixture.assets.lock().unwrap().extend([
        (
            "fixture.bundle".into(),
            (
                StatusCode::OK,
                include_bytes!("../tests/fixtures/bundle-prefix.bin").to_vec(),
            ),
        ),
        (
            "plain.bundle".into(),
            (StatusCode::OK, b"UnityFS\0plain".to_vec()),
        ),
        (
            "sound.acb".into(),
            (StatusCode::OK, b"@UTFsynthetic".to_vec()),
        ),
    ]);
    let path = client.fetch().await.unwrap();
    assert!(std::fs::read(path.join("assets/fixture.bundle"))
        .unwrap()
        .starts_with(b"UnityFS\0"));
    assert_eq!(
        std::fs::read(path.join("assets/sound.acb")).unwrap(),
        b"@UTFsynthetic"
    );
    let receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
    let update = receipt.update.unwrap();
    assert_eq!(update.assets.len(), 3);
    assert!(update.assets[0].decrypted);
    assert_ne!(
        update.assets[0].downloaded_sha256,
        update.assets[0].stored_sha256
    );
    assert_eq!(
        fixture
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "snapshot")
            .count(),
        2
    );
    for (path, auth) in fixture.seen.lock().unwrap().iter() {
        assert_eq!(
            auth,
            if path == "snapshot" {
                "Bearer internal-fixture"
            } else {
                "Basic dXNlcm5hbWU6Y2RuLWZpeHR1cmU="
            }
        );
    }
    assert!(path.join("locations.json").exists());
    task.abort();
}
#[tokio::test]
async fn resource_failure_or_version_change_never_publishes_partial_tree() {
    for case in 0..6 {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("previous-success")).unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        enable_assets(&mut cfg, case == 2);
        if case == 3 {
            cfg.assets.as_mut().unwrap().max_file_bytes = 8;
        }
        let bytes = catalog_fixture(
            &[(
                "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
                CRYPT_PROVIDER,
            )],
            false,
        );
        let (client, fixture, task) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
        let status = if case == 0 {
            StatusCode::FORBIDDEN
        } else if case == 4 {
            StatusCode::FOUND
        } else if case == 5 {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        };
        fixture.assets.lock().unwrap().insert(
            "fixture.bundle".into(),
            (status, b"not a valid encrypted bundle".to_vec()),
        );
        if case == 1 {
            let mut changed: SnapshotResponse =
                sonic_rs::from_str(&fixture.snapshot.lock().unwrap()).unwrap();
            changed.snapshot.resource_version = "r2".into();
            *fixture.after_asset_snapshot.lock().unwrap() =
                Some(sonic_rs::to_string(&changed).unwrap());
        }
        assert!(client.fetch().await.is_err(), "case {case}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(dir.path().join("previous-success").is_dir());
        task.abort();
    }
}

#[tokio::test]
async fn asset_retry_is_bounded_and_total_budget_is_enforced() {
    for retry in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        enable_assets(&mut cfg, false);
        cfg.assets.as_mut().unwrap().max_file_bytes = 8;
        cfg.assets.as_mut().unwrap().max_total_bytes = 8;
        let bytes = catalog_fixture(
            &[
                ("{Fwk.Resource.RemoteAssetDir}/one", CRI_PROVIDER),
                ("{Fwk.Resource.RemoteAssetDir}/two", CRI_PROVIDER),
            ],
            false,
        );
        let (client, fixture, task) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
        let status = if retry {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::OK
        };
        fixture
            .assets
            .lock()
            .unwrap()
            .insert("one".into(), (status, vec![0; 8]));
        fixture
            .assets
            .lock()
            .unwrap()
            .insert("two".into(), (status, vec![0; 8]));
        let error = client.fetch().await.unwrap_err();
        if retry {
            assert!(matches!(error, Error::Status(503)));
        } else {
            assert!(matches!(error, Error::Size));
        }
        assert_eq!(
            fixture
                .seen
                .lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path == "one")
                .count(),
            if retry { 3 } else { 1 }
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        task.abort();
    }
}
#[test]
fn catalog_unicode_and_dynamic_string_chains_are_decoded() {
    use crate::catalog::Catalog;
    let mut bytes = catalog_fixture(&[("placeholder", CRI_PROVIDER)], false);
    let offset = Catalog::parse(&bytes).unwrap().locations[0].id as usize;
    let encoded: Vec<u8> = "音楽"
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    bytes.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    let unicode = bytes.len() as u32 | 0x8000_0000;
    bytes.extend_from_slice(&encoded);
    bytes[offset..offset + 4].copy_from_slice(&unicode.to_le_bytes());
    fn string(bytes: &mut Vec<u8>, s: &str) -> u32 {
        bytes.extend_from_slice(&(s.len() as u32).to_le_bytes());
        let offset = bytes.len() as u32;
        bytes.extend_from_slice(s.as_bytes());
        offset
    }
    let head = string(&mut bytes, "{Fwk.Resource.RemoteAssetDir}");
    let tail = string(&mut bytes, "sound.acb");
    let first = bytes.len() as u32;
    bytes.extend_from_slice(&head.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    let last = bytes.len() as u32;
    bytes.extend_from_slice(&tail.to_le_bytes());
    bytes.extend_from_slice(&first.to_le_bytes());
    bytes[offset + 4..offset + 8].copy_from_slice(&(last | 0x4000_0000).to_le_bytes());
    let parsed = Catalog::parse(&bytes).unwrap();
    assert_eq!(parsed.locations[0].primary_key, "音楽");
    assert_eq!(
        parsed.locations[0].internal_id,
        "{Fwk.Resource.RemoteAssetDir}/sound.acb"
    );
}

fn enable_refresh(cfg: &mut Config) {
    let name = format!("REFRESH_TOKEN_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&name, "api-fixture");
    cfg.refresh_token_env = Some(name);
}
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
#[tokio::test]
async fn invalid_decryption_key_fails_before_any_request() {
    let mut cfg = config();
    enable_assets(&mut cfg, true);
    std::env::set_var(
        &cfg.assets
            .as_ref()
            .unwrap()
            .decrypt
            .as_ref()
            .unwrap()
            .key_hex_env,
        "bad",
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    assert!(matches!(client.fetch().await, Err(Error::Preflight)));
    assert!(f.seen.lock().unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn cache_survives_failed_runs_reuses_verified_bytes_and_repairs_corruption() {
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = output.path().into();
    enable_assets(&mut cfg, false);
    cfg.assets.as_mut().unwrap().cache_directory = Some(cache.path().into());
    let bytes = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b", CRI_PROVIDER),
        ],
        false,
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, bytes.clone(), Duration::ZERO).await;
    f.assets
        .lock()
        .unwrap()
        .insert("a".into(), (StatusCode::OK, b"first".to_vec()));
    // The second resource fails; the completed first download remains a cache entry.
    assert!(matches!(client.fetch().await, Err(Error::Status(404))));
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    f.assets
        .lock()
        .unwrap()
        .insert("b".into(), (StatusCode::OK, b"second".to_vec()));
    let path = client.fetch().await.unwrap();
    let receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt.update.unwrap().cache_hits, 1);
    assert_eq!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "a")
            .count(),
        1
    );
    let snapshot: SnapshotResponse = sonic_rs::from_str(&f.snapshot.lock().unwrap()).unwrap();
    let url = snapshot.catalog_url(&client.config, Utc::now()).unwrap();
    let id = crate::cache::identity(
        &format!("jp:release:iOS:{url}"),
        &hex::encode(Sha256::digest(&bytes)),
        "a",
        assets::Provider::Cri,
    );
    std::fs::write(cache.path().join(id).join("data"), b"wrong").unwrap();
    let repaired = client.fetch().await.unwrap();
    assert_eq!(std::fs::read(repaired.join("assets/a")).unwrap(), b"first");
    assert_eq!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "a")
            .count(),
        2
    );
    // Only integrity-checked complete directories exist; no pending file is published.
    assert!(!std::fs::read_dir(cache.path()).unwrap().any(|p| p
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".pending-")));
    server.abort();
}
#[tokio::test]
async fn encrypted_cache_preserves_ciphertext_and_can_be_redecrypted_on_rerun() {
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = output.path().into();
    enable_assets(&mut cfg, true);
    cfg.assets.as_mut().unwrap().cache_directory = Some(cache.path().into());
    let raw = include_bytes!("../tests/fixtures/bundle-prefix.bin");
    let bytes = catalog_fixture(
        &[(
            "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, bytes.clone(), Duration::ZERO).await;
    f.assets
        .lock()
        .unwrap()
        .insert("fixture.bundle".into(), (StatusCode::OK, raw.to_vec()));
    let first = client.fetch().await.unwrap();
    let second = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(first.join("assets/fixture.bundle")).unwrap(),
        std::fs::read(second.join("assets/fixture.bundle")).unwrap()
    );
    assert_eq!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "fixture.bundle")
            .count(),
        1
    );
    let snapshot: SnapshotResponse = sonic_rs::from_str(&f.snapshot.lock().unwrap()).unwrap();
    let url = snapshot.catalog_url(&client.config, Utc::now()).unwrap();
    let id = crate::cache::identity(
        &format!("jp:release:iOS:{url}"),
        &hex::encode(Sha256::digest(&bytes)),
        "fixture.bundle",
        assets::Provider::EncryptedBundle,
    );
    assert_eq!(
        std::fs::read(cache.path().join(id).join("data")).unwrap(),
        raw
    );
    server.abort();
}
#[test]
fn cache_identity_isolated_by_origin_catalog_version_path_and_provider_and_lock_excludes_writers() {
    use crate::assets::Provider;
    let id = crate::cache::identity(
        "https://one/asset/r1/iOS/h1/catalog_main.bin",
        "hash1",
        "a",
        Provider::Cri,
    );
    for (url, hash, path, provider) in [
        (
            "https://two/asset/r1/iOS/h1/catalog_main.bin",
            "hash1",
            "a",
            Provider::Cri,
        ),
        (
            "https://one/asset/r2/iOS/h1/catalog_main.bin",
            "hash1",
            "a",
            Provider::Cri,
        ),
        (
            "https://one/asset/r1/iOS/h1/catalog_main.bin",
            "hash2",
            "a",
            Provider::Cri,
        ),
        (
            "https://one/asset/r1/iOS/h1/catalog_main.bin",
            "hash1",
            "b",
            Provider::Cri,
        ),
        (
            "https://one/asset/r1/iOS/h1/catalog_main.bin",
            "hash1",
            "a",
            Provider::EncryptedBundle,
        ),
    ] {
        assert_ne!(id, crate::cache::identity(url, hash, path, provider));
    }
    let cache = tempfile::tempdir().unwrap();
    let guard = crate::cache::Guard::acquire(cache.path()).unwrap();
    assert!(matches!(
        crate::cache::Guard::acquire(cache.path()),
        Err(Error::Busy)
    ));
    drop(guard);
    assert!(crate::cache::Guard::acquire(cache.path()).is_ok());
}

#[tokio::test]
async fn offline_verification_checks_every_file_and_exact_catalog_dependency_graph() {
    let output = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = output.path().into();
    enable_assets(&mut cfg, false);
    let bytes = catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound.acb", CRI_PROVIDER)],
        false,
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
    f.assets.lock().unwrap().insert(
        "sound.acb".into(),
        (StatusCode::OK, b"@UTFfixture".to_vec()),
    );
    let path = client.fetch().await.unwrap();
    let report = crate::verify::verify(&path).await.unwrap();
    assert_eq!(report.asset_files_verified, 1);
    let receipt = std::fs::read(path.join("receipt.json")).unwrap();
    for case in 0..4 {
        match case {
            0 => {
                std::fs::write(path.join("assets/sound.acb"), b"@UTFchanged").unwrap();
            }
            1 => {
                std::fs::write(path.join("locations.json"), b"[]").unwrap();
            }
            2 => {
                let mut value: Receipt = sonic_rs::from_slice(&receipt).unwrap();
                value.update.as_mut().unwrap().assets.clear();
                std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap())
                    .unwrap();
            }
            _ => {
                let mut value: Receipt = sonic_rs::from_slice(&receipt).unwrap();
                value.update.as_mut().unwrap().assets[0].relative_path = "../outside".into();
                std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap())
                    .unwrap();
            }
        }
        assert!(crate::verify::verify(&path).await.is_err(), "case {case}");
        std::fs::write(path.join("assets/sound.acb"), b"@UTFfixture").unwrap();
        std::fs::write(path.join("receipt.json"), &receipt).unwrap();
        let catalog =
            crate::catalog::Catalog::parse(&std::fs::read(path.join("catalog_main.bin")).unwrap())
                .unwrap();
        std::fs::write(
            path.join("locations.json"),
            sonic_rs::to_vec(&catalog).unwrap(),
        )
        .unwrap();
    }
    assert!(crate::verify::verify(&path).await.is_ok());
    server.abort();
}
#[tokio::test]
async fn catalog_only_publication_is_structurally_valid_and_offline_verifiable() {
    for good in [false, true] {
        let output = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = output.path().into();
        let bytes = if good {
            catalog()
        } else {
            vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 1, 2, 3, 4]
        };
        let (client, _, server) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
        let result = client.fetch().await;
        if good {
            let report = crate::verify::verify(&result.unwrap()).await.unwrap();
            assert_eq!(report.asset_files_verified, 0);
            assert_eq!(report.planned_remote_files, 1);
        } else {
            assert!(matches!(result, Err(Error::Catalog)));
            assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
        }
        server.abort();
    }
}

#[tokio::test]
async fn cancellation_during_asset_body_removes_staging_preserves_complete_cache_and_releases_lock()
{
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = output.path().into();
    enable_assets(&mut cfg, false);
    cfg.assets.as_mut().unwrap().cache_directory = Some(cache.path().into());
    let catalog = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b", CRI_PROVIDER),
        ],
        false,
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    f.assets
        .lock()
        .unwrap()
        .insert("a".into(), (StatusCode::OK, b"complete".to_vec()));
    f.assets
        .lock()
        .unwrap()
        .insert("b".into(), (StatusCode::OK, b"partial".to_vec()));
    f.stalled_assets.lock().unwrap().insert("b".into());
    let task = tokio::spawn(async move { client.fetch().await });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let partial = std::fs::read_dir(output.path())
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.path().join("assets/b").exists());
            if partial {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    let _ = task.await;
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_dir(cache.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().unwrap().is_dir())
            .count(),
        1
    );
    assert!(crate::cache::Guard::acquire(cache.path()).is_ok());
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn offline_verifier_rejects_symlinked_assets_even_when_target_bytes_match() {
    let output = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = output.path().into();
    enable_assets(&mut cfg, false);
    let bytes = catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    );
    let (client, f, server) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
    f.assets
        .lock()
        .unwrap()
        .insert("sound".into(), (StatusCode::OK, b"correct".to_vec()));
    let path = client.fetch().await.unwrap();
    let outside = external.path().join("sound");
    std::fs::write(&outside, b"correct").unwrap();
    std::fs::remove_file(path.join("assets/sound")).unwrap();
    std::os::unix::fs::symlink(&outside, path.join("assets/sound")).unwrap();
    assert!(matches!(
        crate::verify::verify(&path).await,
        Err(Error::Verification)
    ));
    std::fs::remove_file(path.join("assets/sound")).unwrap();
    std::fs::remove_dir(path.join("assets")).unwrap();
    std::os::unix::fs::symlink(external.path(), path.join("assets")).unwrap();
    assert!(matches!(
        crate::verify::verify(&path).await,
        Err(Error::Verification)
    ));
    server.abort();
}

#[tokio::test]
async fn catalog_retries_transient_status_only_and_cleans_staging() {
    for (status, attempts) in [
        (StatusCode::TOO_MANY_REQUESTS, 3),
        (StatusCode::SERVICE_UNAVAILABLE, 3),
        (StatusCode::FORBIDDEN, 1),
        (StatusCode::PARTIAL_CONTENT, 1),
    ] {
        let output = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = output.path().into();
        let (client, f, server) = serve(cfg, status, catalog(), Duration::ZERO).await;
        assert!(matches!(client.fetch().await, Err(Error::Status(_))));
        assert_eq!(
            f.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|(p, _)| p == "catalog")
                .count(),
            attempts
        );
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
        server.abort();
    }
}

#[test]
fn dotted_versions_are_safe_but_dot_segments_are_not() {
    assert!(component("2.3.4.567"));
    for value in [".", "..", "../x", "x/y", "%2e%2e", "x?y", "x#y"] {
        assert!(!component(value));
    }
}

#[test]
fn provider_plan_preserves_parenthesized_bundle_names() {
    let name = "folder/profile(1)_hash.bundle";
    let id = format!("{{Fwk.Resource.RemoteAssetDir}}/{name}");
    let catalog =
        catalog::Catalog::parse(&catalog_fixture(&[(&id, CRYPT_PROVIDER)], false)).unwrap();
    let plan = catalog
        .plan("https://static.example/asset/2.3.4/iOS/hash")
        .unwrap();
    assert_eq!(plan.assets[0].relative_path, name);
    for path in [
        "../profile(1)",
        "profile(1)?x",
        "profile(1)#x",
        "%2e%2e/profile(1)",
        " profile1.bundle",
        "profile1.bundle ",
        "folder /profile1.bundle",
        "folder/ profile1.bundle",
        " ",
        "profile\t1.bundle",
        "profile\u{a0}1.bundle",
        "profile%261.bundle",
        "profile:1.bundle",
        "profile*1.bundle",
        "profile\\1.bundle",
        "profile'1.bundle",
        "profile\"1.bundle",
        "profile;1.bundle",
        "profile$1.bundle",
    ] {
        assert!(!assets::safe_relative(path), "{path}");
    }
    for path in [
        "stamp_rare_uika&mutsumi&umiri&nyamu&sakiko_001_fd778d59.bundle",
        "a+b,c=d@e~f!g.bundle",
        "cri_assets_cri/sound/sound_se_adv_alarm _clock_8bdf7ba419a2e9aac21add1c9ea0e32e",
    ] {
        assert!(assets::safe_relative(path), "{path}");
    }
}

#[tokio::test]
async fn global_bundle_names_with_path_punctuation_download_verify_and_export() {
    // Global 1.1.0 ships a stamp bundle whose name joins character names with `&`; Global 1.3.0
    // ships sounds with a space in the name. The CDN fixture sees the decoded path.
    let name = "stamp_rare_uika&mutsumi+umiri,nyamu=sakiko@001~x! _fd778d59.bundle";
    let root = tempfile::tempdir().unwrap();
    let mut cfg = global_config(region::Region::Hk, "https://placeholder.example");
    cfg.output = root.path().join("downloads");
    enable_assets(&mut cfg, true);
    let catalog = catalog_fixture(
        &[
            (
                &format!("https://dummy.net/asset/Android/{name}"),
                UNITY_PROVIDER,
            ),
            (
                "https://dummy.net/asset/Android/plain.bundle",
                UNITY_PROVIDER,
            ),
        ],
        true,
    );
    let (client, cdn, task) = serve_global(cfg, &[("catalog_1.0.0.104.bin", catalog)]).await;
    cdn.files
        .lock()
        .unwrap()
        .insert(name.into(), b"UnityFS\0stamp".to_vec());
    let path = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("assets").join(name)).unwrap(),
        b"UnityFS\0stamp"
    );
    assert!(cdn.seen.lock().unwrap().iter().any(|(p, _)| p == name));
    let report = crate::verify::verify(&path).await.unwrap();
    assert!(report.full_catalog);
    assert_eq!(report.asset_files_verified, 2);
    let output = root.path().join("export");
    let yaml = format!(
        "input: {path:?}\noutput: {output:?}\nretain_outputs: true\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n"
    );
    let export: crate::export::ExportConfig = yaml_serde::from_str(&yaml).unwrap();
    let summary = export.run().await.unwrap();
    assert!(summary.complete);
    assert_eq!(summary.catalog_files, 2);
    crate::export_verify::verify(&output, region::Region::Hk)
        .await
        .unwrap();
    task.abort();
}

#[tokio::test]
async fn concurrent_downloads_overlap_and_respect_total_budget() {
    for (total, success) in [(24, true), (16, false)] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.output = dir.path().into();
        enable_assets(&mut cfg, false);
        let assets = cfg.assets.as_mut().unwrap();
        assets.concurrency = 2;
        assets.max_file_bytes = 8;
        assets.max_total_bytes = total;
        let entries = [
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/c", CRI_PROVIDER),
        ];
        let bytes = catalog_fixture(if success { &entries[..2] } else { &entries }, false);
        let (client, fixture, server) = serve(cfg, StatusCode::OK, bytes, Duration::ZERO).await;
        *fixture.asset_gate.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
        for name in ["a", "b", "c"] {
            fixture
                .assets
                .lock()
                .unwrap()
                .insert(name.into(), (StatusCode::OK, b"@UTFtest".to_vec()));
        }
        let result = tokio::time::timeout(Duration::from_secs(3), client.fetch())
            .await
            .expect("two requests must overlap");
        if success {
            let report = verify::verify(&result.unwrap()).await.unwrap();
            assert_eq!(report.asset_files_verified, 2);
        } else {
            assert!(matches!(result, Err(Error::Size)));
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        assert!(!fixture
            .seen
            .lock()
            .unwrap()
            .iter()
            .any(|(path, _)| path == "c"));
        server.abort();
    }
    let mut cfg = config();
    enable_assets(&mut cfg, false);
    for n in [0, 17] {
        cfg.assets.as_mut().unwrap().concurrency = n;
        assert!(cfg.validate().is_err());
    }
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
async fn crypt_provider_preserves_plaintext_builtin_bundles_and_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().join("published");
    enable_assets(&mut cfg, true);
    cfg.assets.as_mut().unwrap().cache_directory = Some(dir.path().join("cache"));
    let catalog = catalog_fixture(
        &[(
            "{Fwk.Resource.RemoteAssetDir}/builtin.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    );
    let (client, fixture, server) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    let raw = b"UnityFS\0synthetic-plaintext".to_vec();
    fixture
        .assets
        .lock()
        .unwrap()
        .insert("builtin.bundle".into(), (StatusCode::OK, raw.clone()));
    for expected_hits in [0, 1] {
        let output = client.fetch().await.unwrap();
        assert_eq!(
            std::fs::read(output.join("assets/builtin.bundle")).unwrap(),
            raw
        );
        let receipt: Receipt =
            sonic_rs::from_slice(&std::fs::read(output.join("receipt.json")).unwrap()).unwrap();
        let update = receipt.update.unwrap();
        assert_eq!(update.cache_hits, expected_hits);
        assert!(!update.assets[0].decrypted);
        assert_eq!(
            update.assets[0].downloaded_sha256,
            update.assets[0].stored_sha256
        );
        assert_eq!(verify::verify(&output).await.unwrap().decrypted_bundles, 0);
    }
    server.abort();
}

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

#[test]
fn regional_snapshots_require_explicit_identity_and_keep_cdn_prefixes() {
    let mut cfg = config();
    cfg.region = region::Region::En;
    cfg.client_version = "1.0.1".into();
    let base = "https://cdn.example/prod/en_fixture";
    cfg.cdn_roots = BTreeMap::from([(
        base.into(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: "U".into(),
            credential_env: "P".into(),
        },
    )]);
    assert!(cfg.validate().is_ok());
    let mut s = snapshot();
    s.snapshot.schema_version = 2;
    s.snapshot.region = Some(region::Region::En);
    s.snapshot.platform = "Android".into();
    s.snapshot.client_version = "1.0.1".into();
    s.snapshot.protocol_version = "1.0.1".into();
    s.snapshot.effective_cdn_root = base.into();
    s.snapshot.credential_ref = "P".into();
    // Global snapshots must state the Global layout (schema 3); schema 2 is JP layout only.
    assert!(s.catalog_url(&cfg, Utc::now()).is_err());
    s.snapshot.schema_version = 3;
    s.snapshot.platform_hash = "0123456789abcdef0123456789abcdef".into();
    s.snapshot.catalog_layout = Some(CatalogLayout::Global);
    s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    s.snapshot.catalog_url = Some(format!("{base}/asset/Android/catalog_r1.bin"));
    s.snapshot.bundle_base_url = Some(format!("{base}/asset/Android"));
    assert_eq!(
        s.catalog_url(&cfg, Utc::now()).unwrap(),
        "https://cdn.example/prod/en_fixture/asset/Android/catalog_r1.bin"
    );
    for region in [
        None,
        Some(region::Region::Jp),
        Some(region::Region::Hk),
        Some(region::Region::Kr),
        Some(region::Region::Cn),
    ] {
        let mut wrong = s.clone();
        wrong.snapshot.region = region;
        assert!(wrong.catalog_url(&cfg, Utc::now()).is_err());
    }
    s.snapshot.schema_version = 1;
    s.snapshot.region = None;
    assert!(s.catalog_url(&cfg, Utc::now()).is_err());
    cfg.region = region::Region::Cn;
    assert!(cfg.validate().is_err());
    for bad in [
        "https://cdn.example/prod/../en",
        "https://cdn.example/%2f/prod",
        "https://cdn.example/prod/en?x=1",
        "https://cdn.example/prod/en/",
    ] {
        assert!(!cdn_root(bad), "{bad}");
    }
}
#[tokio::test]
async fn wrong_region_never_reaches_cdn_even_when_url_and_credentials_match() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    let (client, f, server) = serve(cfg, StatusCode::OK, vec![], Duration::ZERO).await;
    let mut s: SnapshotResponse = sonic_rs::from_str(&f.snapshot.lock().unwrap()).unwrap();
    s.snapshot.schema_version = 2;
    s.snapshot.region = Some(region::Region::Kr);
    *f.snapshot.lock().unwrap() = sonic_rs::to_string(&s).unwrap();
    assert!(matches!(client.fetch().await, Err(Error::Snapshot)));
    assert!(f.seen.lock().unwrap().iter().all(|(p, _)| p == "snapshot"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    server.abort();
}
#[test]
fn cache_identity_separates_regions_even_with_shared_cdn_and_catalog() {
    let id = cache::identity(
        "en:release:Android:https://shared/catalog",
        "same",
        "a",
        assets::Provider::Cri,
    );
    for scope in [
        "kr:release:Android:https://shared/catalog",
        "en:review:Android:https://shared/catalog",
        "en:release:iOS:https://shared/catalog",
    ] {
        assert_ne!(
            id,
            cache::identity(scope, "same", "a", assets::Provider::Cri)
        );
    }
}

#[test]
fn persisted_identity_accepts_legacy_jp_and_rejects_ambiguous_or_reserved_regions() {
    let mut s = snapshot().snapshot;
    assert_eq!(s.region_identity().unwrap(), region::Region::Jp);
    // Legacy regionless schema 1: JP iOS 1.0.3 only.
    s.schema_version = 1;
    s.region = None;
    assert!(s.region_identity().is_err());
    s.protocol_version = "1.0.3".into();
    assert_eq!(s.region_identity().unwrap(), region::Region::Jp);
    s.schema_version = 2;
    assert!(s.region_identity().is_err());
    s.region = Some(region::Region::Cn);
    assert!(s.region_identity().is_err());
    s.region = Some(region::Region::Kr);
    s.platform = "Android".into();
    assert_eq!(s.region_identity().unwrap(), region::Region::Kr);
    s.schema_version = 1;
    assert!(s.region_identity().is_err());
}

#[tokio::test]
async fn job_service_auth_queue_and_real_offline_verification() {
    use crate::{
        jobs::{Job, Status},
        service::{Profile, Service, ServiceConfig},
    };
    use sonic_rs::{JsonContainerTrait, JsonValueTrait};
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = directory.path().join("input");
    let (client, _, upstream) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let publication = client.fetch().await.unwrap();
    upstream.abort();
    let env = format!("SERVICE_TEST_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, "service-only-token");
    let service = Service::open(ServiceConfig {
        user_agent_prefix: None,
        allow_cancel: true,
        completion_notifications: vec![],
        logging: None,
        tls: None,
        access_log: None,
        listen: "127.0.0.1:0".parse().unwrap(),
        token_env: env,
        state_directory: directory.path().join("state"),
        output_directory: directory.path().join("jobs"),
        max_concurrent_jobs: 1,
        max_media_processes: 4,
        max_cpu_stages: Some(1),
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 1,
        retain_terminal_jobs: 10,
        timeout_seconds: 30,
        profiles: BTreeMap::from([(
            "verify".into(),
            Profile {
                storage_config: None,
                region: region::Region::Jp,
                download_config: None,
                export_config: None,
                input: Some(publication),
            },
        )]),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = service.router();
    let http = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::new();
    let endpoint = format!("{url}/api/v1/jobs");
    assert_eq!(
        client.get(&endpoint).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let body = r#"{"region":"jp","profile":"verify","operation":"verify"}"#;
    let response = client
        .post(&endpoint)
        .bearer_auth("service-only-token")
        .header("Idempotency-Key", "verify-catalog-1")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let queued: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
    // Concurrent retries after a lost acknowledgement return one persisted job even with a full queue.
    let retries = (0..12).map(|_| async {
        let response = client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .header("Idempotency-Key", "verify-catalog-1")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let replay: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
        assert_eq!(replay.id, queued.id);
    });
    futures_util::future::join_all(retries).await;
    for headers in [vec![""], vec!["bad key"], vec!["same", "same"]] {
        let mut request = client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body);
        for header in headers {
            request = request.header("Idempotency-Key", header);
        }
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    let response = client
        .post(&endpoint)
        .header("Idempotency-Key", "verify-catalog-1")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body.replace("jp", "en"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body.replace("verify\"}", "update\"}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let cancel = format!("{endpoint}/{}/cancel", queued.id);
    let cancelled: Job = sonic_rs::from_str(
        &client
            .post(cancel)
            .bearer_auth("service-only-token")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(cancelled.status, Status::Cancelled);
    let response = client
        .post(format!("{endpoint}/{}/retry", queued.id))
        .bearer_auth("service-only-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let job: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
    let (stop, rx) = tokio::sync::watch::channel(false);
    let workers = tokio::spawn(async move { service.run_workers(rx).await });
    let complete = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let text = client
                .get(format!("{endpoint}/{}", job.id))
                .bearer_auth("service-only-token")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert!(!text.contains("service-only-token") && !text.contains("cdn-fixture"));
            let job: Job = sonic_rs::from_str(&text).unwrap();
            if job.status.terminal() {
                break job;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(complete.status, Status::Completed);
    let outcome = complete.outcome.as_ref().unwrap();
    assert_eq!(
        outcome.verification.catalog_sha256,
        hex::encode(Sha256::digest(catalog()))
    );
    assert_eq!(outcome.verification.region, region::Region::Jp);
    assert!(!outcome.verification.full_catalog); // This fixture is catalog-only.
    assert!(outcome.export.is_none() && outcome.publication_id.is_none());
    assert!(queued.outcome.is_none() && cancelled.outcome.is_none());
    let persisted: sonic_rs::Value =
        sonic_rs::from_slice(&std::fs::read(directory.path().join("state/jobs.json")).unwrap())
            .unwrap();
    assert!(persisted["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["id"].as_str() == Some(complete.id.as_str())
            && j["outcome"]["verification"]["catalog_sha256"].as_str()
                == Some(outcome.verification.catalog_sha256.as_str())));
    assert_eq!(complete.progress.phase, "verify");
    assert_eq!(Some(complete.progress.completed), complete.progress.total);
    assert!(complete.progress.completed > 0);
    assert!(directory
        .path()
        .join("jobs/jp")
        .join(&job.id)
        .join("verification.json")
        .is_file());
    stop.send(true).unwrap();
    workers.await.unwrap().unwrap();
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    http.abort();
}

// Independently encode the Addressables serialized string-object key table.
fn add_catalog_keys(bytes: &mut Vec<u8>, named: &[(&str, Vec<u32>)]) {
    fn block(b: &mut Vec<u8>, v: &[u8]) -> u32 {
        b.extend_from_slice(&(v.len() as u32).to_le_bytes());
        let p = b.len() as u32;
        b.extend_from_slice(v);
        p
    }
    let old = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let n = u32::from_le_bytes(bytes[old - 4..old].try_into().unwrap()) as usize;
    let mut entries = bytes[old..old + n].to_vec();
    let assembly = block(bytes, b"mscorlib");
    let typename = block(bytes, b"System.String");
    let ty = bytes.len() as u32;
    bytes.extend_from_slice(&assembly.to_le_bytes());
    bytes.extend_from_slice(&typename.to_le_bytes());
    for (name, ids) in named {
        let name = block(bytes, name.as_bytes());
        let data = bytes.len() as u32;
        bytes.extend_from_slice(&name.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let object = bytes.len() as u32;
        bytes.extend_from_slice(&ty.to_le_bytes());
        bytes.extend_from_slice(&data.to_le_bytes());
        let ids = block(
            bytes,
            &ids.iter()
                .flat_map(|id| id.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        entries.extend_from_slice(&object.to_le_bytes());
        entries.extend_from_slice(&ids.to_le_bytes());
    }
    let root = block(bytes, &entries);
    bytes[8..12].copy_from_slice(&root.to_le_bytes());
}
fn labeled_catalog() -> Vec<u8> {
    let mut bytes = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/root.bundle", UNITY_PROVIDER),
            (
                "{Fwk.Resource.RemoteAssetDir}/shared.bundle",
                UNITY_PROVIDER,
            ),
            ("{Fwk.Resource.RemoteAssetDir}/other.bundle", UNITY_PROVIDER),
        ],
        true,
    );
    let catalog = catalog::Catalog::parse(&bytes).unwrap();
    let ids: Vec<_> = catalog.locations.iter().map(|l| l.id).collect();
    add_catalog_keys(
        &mut bytes,
        &[
            ("InitialDownload", vec![ids[0]]),
            ("Everything", vec![ids[0], ids[1]]),
            ("MV", vec![ids[2]]),
        ],
    );
    bytes
}
#[test]
fn native_keys_select_dependencies_deduplicate_and_reject_unknown_names() {
    let c = catalog::Catalog::parse(&labeled_catalog()).unwrap();
    let select = |keys: Vec<&str>| {
        c.select(&catalog::Selection {
            keys: keys.into_iter().map(String::from).collect(),
            ..Default::default()
        })
    };
    assert_eq!(select(vec!["InitialDownload"]).unwrap().locations.len(), 2);
    assert_eq!(
        select(vec!["InitialDownload", "Everything", "InitialDownload"])
            .unwrap()
            .locations
            .len(),
        2
    );
    assert_eq!(
        select(vec!["InitialDownload", "MV"])
            .unwrap()
            .locations
            .len(),
        3
    );
    assert_eq!(select(vec![]).unwrap().locations.len(), 3);
    assert!(matches!(select(vec!["StartApp"]), Err(Error::Selection)));
    // The graph persisted by v1.1 stays byte-compatible; the native catalog remains the key authority.
    assert!(!sonic_rs::to_string(&c).unwrap().contains("InitialDownload"));
}
#[tokio::test]
async fn selected_download_receipt_verifies_exact_subset_without_claiming_full_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = dir.path().into();
    enable_assets(&mut cfg, false);
    cfg.assets.as_mut().unwrap().selection.keys = vec!["InitialDownload".into()];
    let (client, fixture, task) =
        serve(cfg, StatusCode::OK, labeled_catalog(), Duration::ZERO).await;
    fixture.assets.lock().unwrap().extend([
        (
            "root.bundle".into(),
            (StatusCode::OK, b"UnityFS\0root".to_vec()),
        ),
        (
            "shared.bundle".into(),
            (StatusCode::OK, b"UnityFS\0shared".to_vec()),
        ),
    ]);
    let output = client.fetch().await.unwrap();
    let checked = verify::verify(&output).await.unwrap();
    assert_eq!(checked.asset_files_verified, 2);
    assert_eq!(checked.catalog_remote_files, 3);
    assert!(!checked.full_catalog);
    assert!(!output.join("assets/other.bundle").exists());
    let receipt_path = output.join("receipt.json");
    let mut receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
    receipt.update.as_mut().unwrap().selection.keys.clear();
    std::fs::write(receipt_path, sonic_rs::to_vec(&receipt).unwrap()).unwrap();
    assert!(
        verify::verify(&output).await.is_err(),
        "a subset cannot be relabeled as a complete publication"
    );
    task.abort();
}
#[test]
#[ignore = "requires SIRIUS_CATALOG_SAMPLE pointing to the investigated JP catalog"]
fn real_catalog_native_label_membership_matches_independent_reader() {
    let bytes = std::fs::read(std::env::var("SIRIUS_CATALOG_SAMPLE").unwrap()).unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(&bytes)),
        "7157fb3ea3962b02726248c8d37c0b498773ce4ad71b9673433dad2688af39cf"
    );
    let catalog = catalog::Catalog::parse(&bytes).unwrap();
    let legacy_graph = std::path::PathBuf::from(std::env::var("SIRIUS_CATALOG_SAMPLE").unwrap())
        .with_file_name("locations.json");
    assert_eq!(
        sonic_rs::to_vec(&catalog).unwrap(),
        std::fs::read(legacy_graph).unwrap(),
        "v1.1 graph receipts remain byte-compatible"
    );
    for (key, count) in [
        ("InitialDownload", 3289),
        ("Everything", 13364),
        ("MV", 110),
    ] {
        let selected = catalog
            .select(&catalog::Selection {
                keys: vec![key.into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            selected
                .plan("https://static.example/assets")
                .unwrap()
                .assets
                .len(),
            count
        );
    }
    assert_eq!(
        catalog
            .plan("https://static.example/assets")
            .unwrap()
            .assets
            .len(),
        13367
    );
}

#[test]
fn root_filters_keep_required_dependencies_and_prioritize_selected_assets() {
    let catalog = catalog::Catalog::parse(&labeled_catalog()).unwrap();
    let selection = catalog::Selection {
        include: vec!["/root\\.bundle$".into()],
        exclude: vec!["/shared\\.bundle$".into()],
        priority: vec!["^shared\\.bundle$".into()],
        ..Default::default()
    };
    let mut plan = catalog
        .select(&selection)
        .unwrap()
        .plan("https://static.example/assets")
        .unwrap();
    assert_eq!(
        plan.assets.len(),
        2,
        "excluded roots still remain when required as dependencies"
    );
    selection.prioritize(&mut plan).unwrap();
    assert_eq!(plan.assets[0].relative_path, "shared.bundle");
    assert_eq!(plan.assets[1].relative_path, "root.bundle");
    let empty = catalog::Selection {
        include: vec!["^missing$".into()],
        ..Default::default()
    };
    assert!(matches!(catalog.select(&empty), Err(Error::Selection)));
    let invalid = catalog::Selection {
        exclude: vec!["[".into()],
        ..Default::default()
    };
    assert!(invalid.validate().is_err());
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

#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for the real service export pipeline"]
async fn job_service_exports_and_reuses_content_cache_after_restart() {
    check_job_service_media_backend(false).await;
}
#[cfg(feature = "media-ffi")]
#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for FFI service/cache/storage integration"]
async fn ffi_job_service_exports_and_reuses_content_cache_after_restart() {
    check_job_service_media_backend(true).await;
}
async fn check_job_service_media_backend(ffi: bool) {
    use crate::{
        jobs::{Job, Status},
        service::{Profile, Service, ServiceConfig},
    };
    use sonic_rs::JsonValueTrait;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = directory.path().join("input");
    enable_assets(&mut cfg, false);
    let catalog = catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/audio.acb", CRI_PROVIDER)],
        false,
    );
    let (client, fixture, upstream) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    fixture.assets.lock().unwrap().insert(
        "audio.acb".into(),
        (
            StatusCode::OK,
            crate::export::tests::synthetic_acb(0x12345678),
        ),
    );
    let publication = client.fetch().await.unwrap();
    upstream.abort();
    let token = format!("SERVICE_CACHE_{}", uuid::Uuid::new_v4().simple());
    let key = format!("SERVICE_CACHE_KEY_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token, "service-cache-only");
    std::env::set_var(&key, "305419896");
    let export = directory.path().join("export.yaml");
    let cache = directory.path().join("export-cache");
    let yaml = format!("input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {key}\nffmpeg: {:?}\ncache_directory: {:?}\n", std::env::var("SIRIUS_TEST_FFMPEG").unwrap(), cache);
    let yaml = if ffi {
        format!("{yaml}media_backend: ffi\naudio: [wav, flac]\n")
    } else {
        yaml
    };
    let expected_files = if ffi { 3 } else { 2 };
    std::fs::write(&export, &yaml).unwrap();
    let storage = directory.path().join("storage.yaml");
    let destination = directory.path().join("published");
    let config = || ServiceConfig {
        user_agent_prefix: None,
        allow_cancel: true,
        completion_notifications: vec![],
        logging: None,
        tls: None,
        access_log: None,
        listen: "127.0.0.1:0".parse().unwrap(),
        token_env: token.clone(),
        state_directory: directory.path().join("state"),
        output_directory: directory.path().join("jobs"),
        max_concurrent_jobs: 1,
        max_media_processes: 4,
        max_cpu_stages: Some(1),
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 4,
        retain_terminal_jobs: 10,
        timeout_seconds: 30,
        profiles: BTreeMap::from([(
            "export".into(),
            Profile {
                storage_config: Some(storage.clone()),
                region: region::Region::Jp,
                download_config: None,
                export_config: Some(export.clone()),
                input: Some(publication.clone()),
            },
        )]),
    };
    let mut previous = None;
    for (round, expected_hits) in [0, 1, 1].into_iter().enumerate() {
        // Worker policy changes across restarts must preserve verified cache identity.
        std::fs::write(
            &export,
            format!(
                "{yaml}cpu: {{auto_tune: {}, limit_stages: true, budget_ratio: 0.5, reserved: 1, throttle: {{enabled: {}, sample_ms: 50}}}}\nstage_limits: {{auto_tune: {}, acb: 1, usm: 1, hca: 1, image: 1, audio_encode: 1, video_encode: 1}}\n",
                round == 1, cfg!(unix), round != 1
            ),
        )
        .unwrap();
        let failed = round == 2;
        let target = if failed {
            let path = directory.path().join("not-a-directory");
            std::fs::write(&path, "synthetic failure").unwrap();
            path
        } else {
            destination.clone()
        };
        std::fs::write(
            &storage,
            format!(
                "providers:\n  - name: local\n    backend: {{type: local, directory: {:?}}}\n",
                target
            ),
        )
        .unwrap();
        let service = Service::open(config()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/api/v1/jobs", listener.local_addr().unwrap());
        let router = service.router();
        let http = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let (stop, receiver) = tokio::sync::watch::channel(false);
        let workers = tokio::spawn(async move { service.run_workers(receiver).await });
        let client = reqwest::Client::new();
        let response = client
            .post(&endpoint)
            .bearer_auth("service-cache-only")
            .body(r#"{"region":"jp","profile":"export","operation":"export"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let job: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
        let finished = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let text = client
                    .get(format!("{endpoint}/{}", job.id))
                    .bearer_auth("service-cache-only")
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                let job: Job = sonic_rs::from_str(&text).unwrap();
                if job.status.terminal() {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            finished.status,
            if failed {
                Status::Failed
            } else {
                Status::Completed
            }
        );
        if !failed {
            assert_eq!(finished.progress.phase, "publish");
            assert_eq!(finished.progress.completed, expected_files + 2);
        }
        let output = directory
            .path()
            .join("jobs/jp")
            .join(&job.id)
            .join("exports");
        let summary: crate::export::ExportSummary =
            sonic_rs::from_slice(&std::fs::read(output.join("summary.json")).unwrap()).unwrap();
        assert!(summary.complete && summary.full_catalog && summary.full_export);
        assert_eq!(summary.cache_hits, expected_hits);
        assert_eq!(summary.output_files, expected_files as usize);
        assert_eq!(summary.media_fallbacks, 0);
        assert_eq!(
            summary.ffi_conversions,
            usize::from(ffi && expected_hits == 0)
        );
        let verification: sonic_rs::Value = sonic_rs::from_slice(
            &std::fs::read(output.parent().unwrap().join("export-verification.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            verification["files_verified"].as_u64(),
            Some(expected_files)
        );
        assert_eq!(
            verification["bytes_verified"].as_u64(),
            Some(summary.output_bytes)
        );
        let wav = std::fs::read(output.join("00000/00000.wav")).unwrap();
        let receipt = output.parent().unwrap().join("publication.json");
        if failed {
            assert!(finished.outcome.is_none());
            assert!(!receipt.exists());
        } else {
            let value: sonic_rs::Value =
                sonic_rs::from_slice(&std::fs::read(receipt).unwrap()).unwrap();
            let outcome = finished.outcome.as_ref().unwrap();
            assert_eq!(outcome.verification.catalog_sha256, summary.catalog_sha256);
            assert!(outcome.verification.full_catalog);
            let exported = outcome.export.as_ref().unwrap();
            assert!(exported.full_export && exported.retained);
            assert_eq!(exported.files, summary.output_files);
            assert_eq!(exported.bytes, summary.output_bytes);
            assert_eq!(outcome.publication_id.as_deref(), value["id"].as_str());
            let prefix = value["providers"][0]["prefix"].as_str().unwrap();
            assert_eq!(
                std::fs::read(destination.join(prefix).join("00000/00000.wav")).unwrap(),
                wav
            );
            assert!(destination.join(prefix).join("complete.json").is_file());
        }

        if let Some(previous) = previous {
            assert_eq!(wav, previous);
        }
        previous = Some(wav);
        stop.send(true).unwrap();
        workers.await.unwrap().unwrap();
        http.abort();
        let _ = http.await;
    }
    std::env::remove_var(token);
    std::env::remove_var(key);
}

/// A job whose export has a failed resource completes only under an explicit partial-publication
/// allowance, and reports the failure in its outcome and the published version.
#[cfg(unix)]
#[tokio::test]
async fn job_publishes_partially_only_when_the_stable_layout_allows_it() {
    use crate::{
        jobs::{Job, Status},
        service::{Profile, Service, ServiceConfig},
    };
    use sonic_rs::JsonValueTrait;
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = directory.path().join("input");
    enable_assets(&mut cfg, false);
    let catalog = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/good.acb", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/bad.acb", CRI_PROVIDER),
        ],
        false,
    );
    let (client, fixture, upstream) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    fixture.assets.lock().unwrap().insert(
        "good.acb".into(),
        (
            StatusCode::OK,
            crate::export::tests::synthetic_acb(0x12345678),
        ),
    );
    fixture.assets.lock().unwrap().insert(
        "bad.acb".into(),
        (StatusCode::OK, b"neither ACB nor USM".to_vec()),
    );
    let publication = client.fetch().await.unwrap();
    upstream.abort();
    let token = format!("SERVICE_PARTIAL_{}", uuid::Uuid::new_v4().simple());
    let key = format!("SERVICE_PARTIAL_KEY_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token, "service-partial-only");
    std::env::set_var(&key, "305419896");
    // WAV export needs no media tool; the exporter only checks that one is configured.
    let ffmpeg = directory.path().join("ffmpeg");
    std::fs::write(&ffmpeg, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
    let export = directory.path().join("export.yaml");
    std::fs::write(
        &export,
        format!("input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {key}\nffmpeg: {ffmpeg:?}\n"),
    )
    .unwrap();
    let storage = directory.path().join("storage.yaml");
    let destination = directory.path().join("published");
    let config = ServiceConfig {
        user_agent_prefix: None,
        allow_cancel: true,
        completion_notifications: vec![],
        logging: None,
        tls: None,
        access_log: None,
        listen: "127.0.0.1:0".parse().unwrap(),
        token_env: token.clone(),
        state_directory: directory.path().join("state"),
        output_directory: directory.path().join("jobs"),
        max_concurrent_jobs: 1,
        max_media_processes: 4,
        max_cpu_stages: Some(1),
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 4,
        retain_terminal_jobs: 10,
        timeout_seconds: 30,
        profiles: BTreeMap::from([(
            "export".into(),
            Profile {
                storage_config: Some(storage.clone()),
                region: region::Region::Jp,
                download_config: None,
                export_config: Some(export.clone()),
                input: Some(publication.clone()),
            },
        )]),
    };
    let write_storage = |allowance: usize| {
        std::fs::write(
            &storage,
            format!(
                "providers:\n  - name: local\n    prefix: jp\n    layout: {{type: stable, max_failed_resources: {allowance}}}\n    backend: {{type: local, directory: {:?}}}\n",
                destination
            ),
        )
        .unwrap()
    };
    write_storage(0);
    let service = Service::open(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/api/v1/jobs", listener.local_addr().unwrap());
    let router = service.router();
    let http = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let workers = tokio::spawn(async move { service.run_workers(receiver).await });
    let http_client = reqwest::Client::new();
    for allowance in [0, 1] {
        write_storage(allowance);
        let response = http_client
            .post(&endpoint)
            .bearer_auth("service-partial-only")
            .body(r#"{"region":"jp","profile":"export","operation":"export"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let job: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
        let finished = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let text = http_client
                    .get(format!("{endpoint}/{}", job.id))
                    .bearer_auth("service-partial-only")
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                let job: Job = sonic_rs::from_str(&text).unwrap();
                if job.status.terminal() {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let version = destination.join("jp/_sirius/version.json");
        if allowance == 0 {
            assert_eq!(finished.status, Status::Failed);
            assert!(finished.outcome.is_none() && !version.exists());
            continue;
        }
        assert_eq!(finished.status, Status::Completed, "{:?}", finished.failure);
        let outcome = finished.outcome.unwrap();
        let exported = outcome.export.unwrap();
        assert_eq!((exported.failed, exported.full_export), (1, true));
        assert!(outcome.publication_id.is_some());
        let version: sonic_rs::Value =
            sonic_rs::from_slice(&std::fs::read(version).unwrap()).unwrap();
        assert_eq!(version["failed_resources"].as_u64(), Some(1));
        assert_eq!(
            version["verification"]["failed_resources"][0].as_str(),
            Some("bad.acb")
        );
        let manifest = std::fs::read_to_string(destination.join("jp/_sirius/files.jsonl")).unwrap();
        assert!(manifest.contains("good.acb") && !manifest.contains("bad.acb"));
    }
    stop.send(true).unwrap();
    workers.await.unwrap().unwrap();
    http.abort();
    let _ = http.await;
    std::env::remove_var(token);
    std::env::remove_var(key);
}

fn listener_tls_config(root: &std::path::Path) -> crate::server::TlsConfig {
    let cert = root.join("cert.pem");
    let key = root.join("key.pem");
    std::fs::write(&cert, include_bytes!("../tests/fixtures/listener-cert.pem")).unwrap();
    std::fs::write(&key, include_bytes!("../tests/fixtures/listener-key.pem")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    crate::server::TlsConfig {
        certificate_file: cert,
        private_key_file: key,
        handshake_timeout_ms: 100,
    }
}
#[test]
fn listener_tls_rejects_invalid_mismatched_oversized_and_unsafe_key_files() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = listener_tls_config(root.path());
    assert!(cfg.load().is_ok());
    cfg.handshake_timeout_ms = 0;
    assert!(cfg.load().is_err());
    cfg.handshake_timeout_ms = 100;
    std::fs::write(
        &cfg.certificate_file,
        include_bytes!("../tests/fixtures/listener-other-cert.pem"),
    )
    .unwrap();
    assert!(cfg.load().is_err()); // Valid PEM, but its public key does not match.
    std::fs::write(
        &cfg.certificate_file,
        include_bytes!("../tests/fixtures/listener-cert.pem"),
    )
    .unwrap();
    std::fs::write(&cfg.private_key_file, b"invalid private key").unwrap();
    let error = cfg.load().err().unwrap().to_string();
    assert!(
        !error.contains("invalid private key") && !error.contains(root.path().to_str().unwrap())
    );
    std::fs::write(&cfg.private_key_file, vec![b'x'; 128 * 1024 + 1]).unwrap();
    assert!(cfg.load().is_err());
    let cfg = listener_tls_config(root.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            &cfg.private_key_file,
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(cfg.load().is_err());
        std::fs::set_permissions(
            &cfg.private_key_file,
            std::fs::Permissions::from_mode(0o640),
        )
        .unwrap();
        assert!(cfg.load().is_ok());
    }
    std::fs::remove_file(&cfg.private_key_file).unwrap();
    assert!(cfg.load().is_err());
}
#[tokio::test]
async fn https_listener_preserves_auth_http2_peer_address_and_graceful_shutdown() {
    use tokio::io::AsyncReadExt;
    let root = tempfile::tempdir().unwrap();
    let cfg = listener_tls_config(root.path());
    let tls = cfg.load().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let entered = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let release = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let handler_entered = entered.clone();
    let handler_release = release.clone();
    let router = axum::Router::new()
        .route(
            "/slow",
            axum::routing::get(move || {
                let entered = handler_entered.clone();
                let release = handler_release.clone();
                async move {
                    entered.add_permits(1);
                    release.acquire().await.unwrap().forget();
                    "drained"
                }
            }),
        )
        .route("/health", axum::routing::get(|| async { "ok" }))
        .route(
            "/private",
            axum::routing::get(
                |headers: axum::http::HeaderMap,
                 axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<
                    std::net::SocketAddr,
                >| async move {
                    if headers
                        .get("authorization")
                        .is_some_and(|v| v == "Bearer listener-test")
                    {
                        (axum::http::StatusCode::OK, peer.ip().to_string())
                    } else {
                        (axum::http::StatusCode::UNAUTHORIZED, "unauthorized".into())
                    }
                },
            ),
        );
    let log_path = root.path().join("listener-access.log");
    let access = crate::access_log::AccessLog::new(access_log_config(log_path.clone())).unwrap();
    let router = access.wrap(router);
    let (stop, signal) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(crate::server::serve(listener, router, Some(tls), async {
        let _ = signal.await;
    }));
    let certificate =
        reqwest::Certificate::from_pem(include_bytes!("../tests/fixtures/listener-cert.pem"))
            .unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .tls_certs_only([certificate])
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("https://{address}");
    assert_eq!(
        client
            .get(format!("{url}/health"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(
        client
            .get(format!("{url}/private"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let response = client
        .get(format!("{url}/private"))
        .bearer_auth("listener-test")
        .header("x-forwarded-for", "198.51.100.44")
        .send()
        .await
        .unwrap();
    assert_eq!(response.version(), reqwest::Version::HTTP_2);
    assert_eq!(response.text().await.unwrap(), "127.0.0.1");
    let untrusted = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    assert!(untrusted.get(format!("{url}/health")).send().await.is_err());
    assert!(client
        .get(format!("http://{address}/health"))
        .send()
        .await
        .is_err());
    // A silent TCP peer cannot occupy a TLS handshake indefinitely.
    let mut stalled = tokio::net::TcpStream::connect(address).await.unwrap();
    let mut byte = [0];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), stalled.read(&mut byte))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    let request = client.get(format!("{url}/slow"));
    let pending = tokio::spawn(async move { request.send().await.unwrap().text().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(1), entered.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    stop.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!task.is_finished(), "shutdown must drain an active request");
    release.add_permits(1);
    assert_eq!(pending.await.unwrap(), "drained");
    tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
    drop(access);
    let raw = std::fs::read_to_string(log_path).unwrap();
    let rows: Vec<AccessRecord> = raw
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 4);
    assert!(rows
        .iter()
        .all(|r| r.peer_ip.as_deref() == Some("127.0.0.1")));
    assert!(rows.iter().any(|r| r.status == Some(401)));
    assert!(rows
        .iter()
        .any(|r| r.client_ip.as_deref() == Some("198.51.100.44")));
    assert!(!raw.contains("listener-test"));
}
#[tokio::test]
async fn plain_listener_remains_available_without_tls_configuration() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, signal) = tokio::sync::oneshot::channel();
    let router = axum::Router::new().route("/health", axum::routing::get(|| async { "ok" }));
    let task = tokio::spawn(crate::server::serve(listener, router, None, async {
        let _ = signal.await;
    }));
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("http://{address}/health"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

fn access_log_config(path: std::path::PathBuf) -> crate::access_log::Config {
    crate::access_log::Config {
        output: crate::access_log::Output::File {
            path,
            rotation: crate::access_log::Rotation::Never,
            max_files: 7,
        },
        trusted_proxies: vec![
            "127.0.0.0/8".into(),
            "10.0.0.0/8".into(),
            "::1/128".into(),
            "fd00::/8".into(),
        ],
        ..Default::default()
    }
}
#[derive(serde::Deserialize)]
struct AccessRecord {
    request_id: String,
    method: String,
    route: String,
    peer_ip: Option<String>,
    client_ip: Option<String>,
    status: Option<u16>,
    outcome: String,
}
#[tokio::test]
async fn access_log_redacts_identifiers_and_resolves_only_trusted_forwarding_chains() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    let log = crate::access_log::AccessLog::new(access_log_config(path.clone())).unwrap();
    let app = log.wrap(
        axum::Router::new()
            .route(
                "/players/{id}",
                axum::routing::get(
                    |axum::Extension(ip): axum::Extension<crate::access_log::ClientIp>| async move {
                        ip.0.map(|p| p.to_string()).unwrap_or_default()
                    },
                ),
            )
            .route(
                "/denied",
                axum::routing::get(|| async { axum::http::StatusCode::UNAUTHORIZED }),
            ),
    );
    let mut ids = vec![];
    for (peer, forwarded, expected) in [
        ("203.0.113.9:123", "198.51.100.1", "203.0.113.9"),
        ("127.0.0.1:123", "198.51.100.1, 10.0.0.2", "198.51.100.1"),
        (
            "127.0.0.1:123",
            "192.0.2.66, 203.0.113.7, 10.0.0.2",
            "203.0.113.7",
        ),
        ("127.0.0.1:123", "unknown, 10.0.0.2", "127.0.0.1"),
        ("[::ffff:127.0.0.1]:123", "198.51.100.1", "198.51.100.1"),
        ("[::1]:123", "2001:db8::2, fd00::1", "2001:db8::2"),
    ] {
        let mut request = axum::http::Request::get("/players/private-player-id?token=query-secret")
            .header("authorization", "Bearer secret-token")
            .header("cookie", "secret-cookie")
            .header("x-request-id", "attacker-request-id")
            .header("x-forwarded-for", forwarded)
            .body(axum::body::Body::from("secret-body"))
            .unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            peer.parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.clone().oneshot(request).await.unwrap();
        ids.push(
            response.headers()["x-request-id"]
                .to_str()
                .unwrap()
                .to_owned(),
        );
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .as_ref(),
            expected.as_bytes()
        );
    }
    // Ambiguous repeated forwarding headers are ignored rather than concatenated.
    let mut request = axum::http::Request::get("/denied")
        .header("x-forwarded-for", "198.51.100.1")
        .body(axum::body::Body::empty())
        .unwrap();
    request
        .headers_mut()
        .append("x-forwarded-for", "192.0.2.1".parse().unwrap());
    request.extensions_mut().insert(axum::extract::ConnectInfo(
        "127.0.0.1:123".parse::<std::net::SocketAddr>().unwrap(),
    ));
    assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 401);
    let request = axum::http::Request::get("/unmatched-secret?token=query-secret")
        .header("x-forwarded-for", "198.51.100.1")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 404);
    drop(app);
    drop(log); // Worker guard flushes queued lines.
    let raw = std::fs::read_to_string(path).unwrap();
    for secret in [
        "private-player-id",
        "query-secret",
        "secret-token",
        "secret-cookie",
        "secret-body",
        "attacker-request-id",
        "unmatched-secret",
    ] {
        assert!(!raw.contains(secret));
    }
    let rows: Vec<AccessRecord> = raw
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 8);
    for (i, row) in rows[..6].iter().enumerate() {
        assert_eq!(row.request_id, ids[i]);
        assert!(uuid::Uuid::parse_str(&row.request_id).is_ok());
        assert_eq!(row.route, "/players/{id}");
        assert_eq!(row.method, "GET");
        assert_eq!(row.status, Some(200));
        assert_eq!(row.outcome, "response");
    }
    assert_eq!(rows[0].client_ip.as_deref(), Some("203.0.113.9"));
    assert_eq!(rows[2].client_ip.as_deref(), Some("203.0.113.7"));
    assert_eq!(rows[4].peer_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(rows[6].client_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(rows[7].route, "<unmatched>");
    assert!(rows[7].client_ip.is_none());
}
#[tokio::test]
async fn cancelled_access_request_is_recorded_and_text_files_append() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    std::fs::write(&path, "previous\n").unwrap();
    let mut config = access_log_config(path.clone());
    config.format = crate::access_log::Format::Text;
    let log = crate::access_log::AccessLog::new(config).unwrap();
    let entered = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let signal = entered.clone();
    let app = log.wrap(axum::Router::new().route(
        "/pending",
        axum::routing::get(move || {
            let signal = signal.clone();
            async move {
                signal.add_permits(1);
                std::future::pending::<()>().await;
                "unreachable"
            }
        }),
    ));
    let task = tokio::spawn(
        app.oneshot(
            axum::http::Request::get("/pending?ignored-secret")
                .body(axum::body::Body::empty())
                .unwrap(),
        ),
    );
    tokio::time::timeout(Duration::from_secs(1), entered.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    drop(log);
    let lines = std::fs::read_to_string(path).unwrap();
    assert!(lines.starts_with("previous\n"));
    assert_eq!(lines.lines().count(), 2);
    assert!(lines.contains("outcome=cancelled"));
    assert!(lines.contains("status=-"));
    assert!(!lines.contains("ignored-secret"));
}
#[test]
fn access_log_configuration_rejects_bad_trust_headers_and_unbounded_queues() {
    for text in [
        "queue_capacity: 0",
        "queue_capacity: 65537",
        "trusted_proxies: [not-a-cidr]",
        "proxy_header: authorization",
        "proxy_header: 'invalid header'",
        "output: {type: file, path: /, max_files: 7}",
        "output: {type: file, path: access.log, max_files: 0}",
    ] {
        let config: crate::access_log::Config = yaml_serde::from_str(text).unwrap();
        assert!(config.validate().is_err(), "{text}");
    }
    assert!(yaml_serde::from_str::<crate::access_log::Config>(
        "output: {type: stdout, path: ignored}"
    )
    .is_err());
}

#[path = "network_tests.rs"]
mod network_tests;

#[test]
fn application_logging_filters_levels_fields_and_dependency_targets_and_flushes_on_drop() {
    use crate::{
        access_log::{Format, Output, Rotation},
        application_log,
    };
    use sonic_rs::JsonValueTrait;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    for _ in 0..2 {
        let config = application_log::Config {
            level: application_log::Level::Info.into(),
            format: Format::Json,
            output: Output::File {
                path: path.clone(),
                rotation: Rotation::Never,
                max_files: 7,
            },
            queue_capacity: 128,
        };
        let (subscriber, guard) = config.subscriber().unwrap();
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!("debug-must-not-appear");
            tracing::info!(target: "reqwest::connect", "dependency-secret-must-not-appear");
            tracing::info!(
                authorization = "credential-must-not-appear",
                body = "body-must-not-appear",
                completed = 7_u64,
                stage = "verify\nforged-line",
                "safe application event"
            );
            tracing::warn!(error_code = "synthetic_failure", "safe failure event");
        });
        drop(guard);
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<sonic_rs::Value> = text
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["fields"]["completed"].as_u64(), Some(7));
    assert_eq!(
        rows[0]["fields"]["stage"].as_str(),
        Some("verify\nforged-line")
    );
    assert_eq!(rows[1]["level"].as_str(), Some("WARN"));
    assert!(!text.contains("must-not-appear"));
    assert!(!text.contains("\nforged-line"));
    assert!(rows
        .iter()
        .all(|row| row["queue_dropped_records"].as_u64() == Some(0)));
}

#[test]
fn application_logging_off_text_bounds_and_invalid_output_are_enforced() {
    use crate::{
        access_log::{Format, Output, Rotation},
        application_log,
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("events.log");
    let mut config = application_log::Config {
        level: application_log::Level::Off.into(),
        format: Format::Text,
        output: Output::File {
            path: path.clone(),
            rotation: Rotation::Never,
            max_files: 3,
        },
        queue_capacity: 32,
    };
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::error!("off-must-not-appear");
    });
    drop(guard);
    assert!(std::fs::read_to_string(&path).unwrap().is_empty());
    config.level = application_log::Level::Trace.into();
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::trace!(stage = "雪".repeat(2000), "bounded application event");
    });
    drop(guard);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(text.contains("TRACE"));
    assert!(text.len() < 1400);
    config.queue_capacity = 0;
    assert!(config.validate().is_err());
    config.queue_capacity = 32;
    let blocked = root.path().join("blocked");
    std::fs::write(&blocked, b"not a directory").unwrap();
    config.output = Output::File {
        path: blocked.join("must-not-appear.log"),
        rotation: Rotation::Never,
        max_files: 3,
    };
    let error = config.subscriber().err().unwrap().to_string();
    assert!(!error.contains("must-not-appear"));
    for yaml in [
        "level: verbose",
        "queue_capacity: 65537",
        "output: {type: stderr, path: ignored}",
        "output: {type: file, path: log, max_files: 0}",
    ] {
        assert!(!yaml_serde::from_str::<application_log::Config>(yaml)
            .is_ok_and(|c| c.validate().is_ok()));
    }
}

#[test]
fn application_log_level_directives_parse_strictly() {
    use crate::application_log::{Config, Levels};
    let parse = |text: &str| {
        yaml_serde::from_str::<Config>(text).is_ok_and(|config| config.validate().is_ok())
    };
    for text in [
        "level: off",
        "level: trace",
        "level: 'warn,sirius_asset_updater::export=debug'",
        "level: 'info,sirius_asset_updater=error,sirius_asset_updater::jobs=off'",
    ] {
        assert!(parse(text), "{text}");
    }
    // Dependency targets can never match the application-only layer, so they are refused.
    for text in [
        "level: 'info,hyper=warn'",
        "level: 'info,sirius_asset_updater_x=warn'",
    ] {
        assert!(!parse(text), "{text}");
    }
    // Application-prefixed targets make the 1024-byte bound the binding limit
    // (the 64-target cap stays as a second guard).
    let many = (0..30)
        .map(|i| format!(",sirius_asset_updater::t{i}=debug"))
        .collect::<String>();
    assert!(many.len() < 1020);
    assert!(format!("info{many}").parse::<Levels>().is_ok());
    let wide = (0..9)
        .map(|i| format!(",sirius_asset_updater::t{i}_{}=debug", "x".repeat(110)))
        .collect::<String>();
    for text in [
        String::new(),
        "INFO".into(),
        "warning".into(),
        "info,".into(),
        ",info".into(),
        "info,,sirius_asset_updater::a=debug".into(),
        "info,debug".into(),
        "info,sirius_asset_updater::a".into(),
        "info,=debug".into(),
        "info,sirius_asset_updater::a=verbose".into(),
        "info,sirius_asset_updater::a=".into(),
        "info,sirius_asset_updater::a b=debug".into(),
        "info, sirius_asset_updater::a=debug".into(),
        "info,sirius_asset_updater::a-b=debug".into(),
        "info,sirius_asset_updater::a.b=debug".into(),
        "info,sirius_asset_updater::a=debug=trace".into(),
        "info,sirius_asset_updater::a=debug,sirius_asset_updater::a=trace".into(),
        "sirius_asset_updater=debug".into(),
        format!("info{wide}"),
    ] {
        assert!(text.parse::<Levels>().is_err(), "{text}");
        let yaml = format!("level: '{text}'");
        assert!(!parse(&yaml), "{yaml}");
    }
    assert!(!parse("level: 1"));
    assert!(!parse("level: [info]"));
    assert!(!parse("format: template"));
}

#[test]
fn application_log_level_directives_filter_emitted_events_by_target() {
    use crate::{
        access_log::{Format, Output, Rotation},
        application_log,
    };
    use sonic_rs::JsonValueTrait;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    let config = application_log::Config {
        level: "warn,sirius_asset_updater::export=debug,sirius_asset_updater::export::cache=off,\
                sirius_asset_updater::exp=trace"
            .parse()
            .unwrap(),
        format: Format::Json,
        output: Output::File {
            path: path.clone(),
            rotation: Rotation::Never,
            max_files: 7,
        },
        queue_capacity: 128,
    };
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(target: "sirius_asset_updater", "root-info-dropped");
        tracing::warn!(target: "sirius_asset_updater", "root-warn");
        tracing::info!(target: "sirius_asset_updater::jobs", "jobs-info-dropped");
        tracing::debug!(target: "sirius_asset_updater::export", "export-debug");
        tracing::trace!(target: "sirius_asset_updater::export", "export-trace-dropped");
        tracing::debug!(target: "sirius_asset_updater::export::media", "media-debug");
        tracing::error!(target: "sirius_asset_updater::export::cache", "cache-error-dropped");
        tracing::debug!(target: "sirius_asset_updater::exporter", "exporter-debug-dropped");
        tracing::trace!(target: "sirius_asset_updater::exp", "exp-trace");
        tracing::trace!(target: "sirius_asset_updater::exp::inner", "exp-inner-trace");
        tracing::error!(target: "hyper", "dependency-dropped");
        tracing::error!(target: "hyper::proto", "dependency-child-dropped");
    });
    drop(guard);
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<sonic_rs::Value> = text
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    let messages: Vec<_> = rows
        .iter()
        .map(|row| row["fields"]["message"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        messages,
        [
            "root-warn",
            "export-debug",
            "media-debug",
            "exp-trace",
            "exp-inner-trace"
        ]
    );
    assert_eq!(
        rows[2]["target"].as_str(),
        Some("sirius_asset_updater::export::media")
    );
    assert!(!text.contains("-dropped"));
}

#[test]
fn access_log_template_configuration_is_bounded_and_rejects_unknown_placeholders() {
    let load = |text: &str| {
        yaml_serde::from_str::<crate::access_log::Config>(text)
            .is_ok_and(|config| config.validate().is_ok())
    };
    // The original Haruki default template, including its trailing newline.
    assert!(load(
        "{format: template, template: \"[${time}] ${status} - ${method} ${path} ${latency}\\n\"}"
    ));
    assert!(load(
        "{format: template, template: 'id=${request_id} ${route} ${peer_ip} ${client_ip} \
         ${outcome} ${duration_ms} ${queue_dropped_records} $ {} literal'}"
    ));
    let long = format!("{{format: template, template: '{}'}}", "x".repeat(1025));
    for text in [
        "format: template",
        "{format: json, template: '${status}'}",
        "{format: text, template: '${status}'}",
        "{format: template, template: ''}",
        "{format: template, template: \"\\n\"}",
        "{format: template, template: '${ip}'}",
        "{format: template, template: '${STATUS}'}",
        "{format: template, template: '${}'}",
        "{format: template, template: '${status'}",
        "{format: template, template: '${env:HOME}'}",
        "{format: template, template: \"${status}\\t${method}\"}",
        "{format: template, template: \"${status}\\n${method}\"}",
        "{format: template, template: \"${status}\\r\\n\"}",
        "{format: template, template: \"${status}\\n\\n\"}",
        "{format: template, template: \"${status}\\u2028\"}",
        "{format: template, template: \"\\e[31m${status}\"}",
        long.as_str(),
    ] {
        assert!(!load(text), "{text}");
    }
    let mut escaped = String::new();
    crate::access_log::escape_into(&mut escaped, "a\nb\r\u{1b}\\c\u{2028}雪 \"q\"");
    assert_eq!(escaped, "a\\nb\\r\\u{1b}\\\\c\\u{2028}雪 \"q\"");
}

#[tokio::test]
async fn access_log_template_renders_escaped_lines_without_raw_paths() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    let mut config = access_log_config(path.clone());
    config.format = crate::access_log::Format::Template;
    config.template = Some(
        "[${time}] ${status} - ${method} ${path} ${latency} client=${client_ip} \
         peer=${peer_ip} id=${request_id} ${outcome} ${duration_ms}ms q=${queue_dropped_records}\n"
            .into(),
    );
    let log = crate::access_log::AccessLog::new(config).unwrap();
    let app =
        log.wrap(axum::Router::new().route("/players/{id}", axum::routing::get(|| async { "ok" })));
    let mut ids = vec![];
    for uri in [
        "/players/%0Aforged%0D%0A${method}%1B?q=%0Ainjected-query",
        "/players/plain-secret",
        "/unmatched%0Aforged-unmatched",
    ] {
        let mut request = axum::http::Request::get(uri)
            .header("x-forwarded-for", "unknown, 10.0.0.2")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            "127.0.0.1:123".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.clone().oneshot(request).await.unwrap();
        ids.push(
            response.headers()["x-request-id"]
                .to_str()
                .unwrap()
                .to_owned(),
        );
    }
    drop(app);
    drop(log);
    let raw = std::fs::read_to_string(path).unwrap();
    for secret in ["forged", "injected", "plain-secret", "%0A", "\r", "\u{1b}"] {
        assert!(!raw.contains(secret), "{secret}");
    }
    let lines: Vec<_> = raw.lines().collect();
    assert_eq!(lines.len(), 3);
    for (line, (id, (status, route))) in lines.iter().zip(ids.iter().zip([
        ("200", "/players/{id}"),
        ("200", "/players/{id}"),
        ("404", "<unmatched>"),
    ])) {
        let (time, rest) = line.strip_prefix('[').unwrap().split_once("] ").unwrap();
        assert!(chrono::DateTime::parse_from_rfc3339(time).is_ok());
        let fields: Vec<_> = rest.split(' ').collect();
        assert_eq!(fields[..4], [status, "-", "GET", route]);
        assert!(fields[4].ends_with("ms") || fields[4].ends_with('s'));
        assert!(fields[4]
            .trim_end_matches(['m', 's'])
            .parse::<f64>()
            .is_ok());
        // An invalid forwarding chain falls back to the trusted socket peer.
        assert_eq!(
            fields[5..8],
            ["client=127.0.0.1", "peer=127.0.0.1", &format!("id={id}")]
        );
        assert_eq!(fields[8], "response");
        assert!(fields[9].trim_end_matches("ms").parse::<u64>().is_ok());
        assert_eq!(fields[10], "q=0");
    }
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
async fn completion_delivery_restarts_retries_and_does_not_repeat_pipeline() {
    use crate::{
        completion_notify,
        jobs::{Completion, Job},
        service::{Service, ServiceConfig},
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tower::ServiceExt;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = directory.path().join("input");
    let (catalog_client, _, upstream) = serve(cfg, StatusCode::OK, catalog(), Duration::ZERO).await;
    let publication = catalog_client.fetch().await.unwrap();
    upstream.abort();
    let notice_env = format!("NOTICE_{}", uuid::Uuid::new_v4().simple());
    let service_env = format!("SERVICE_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&notice_env, "synthetic-notice-only");
    std::env::set_var(&service_env, "synthetic-service-only");
    let healthy_env = format!("NOTICE_HEALTHY_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&healthy_env, "synthetic-healthy-only");
    let healthy_hits = Arc::new(AtomicUsize::new(0));
    let healthy = healthy_hits.clone();
    let attempts = Arc::new(AtomicUsize::new(0));
    let received = Arc::new(tokio::sync::Mutex::new(Vec::<Completion>::new()));
    let count = attempts.clone();
    let events = received.clone();
    let receiver = axum::Router::new().route(
        "/notice",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: bytes::Bytes| {
            let count = count.clone();
            let events = events.clone();
            async move {
                assert_eq!(headers["authorization"], "Bearer synthetic-notice-only");
                let event: Completion = sonic_rs::from_slice(&body).unwrap();
                assert_eq!(headers["idempotency-key"], event.job_id);
                assert!(event.outcome.verification.catalog_verified);
                events.lock().await.push(event.clone());
                match count.fetch_add(1, Ordering::SeqCst) {
                    0 => (StatusCode::SERVICE_UNAVAILABLE, "retry later".to_string()),
                    1 => (
                        StatusCode::ACCEPTED,
                        r#"{"schema_version":1,"job_id":"wrong"}"#.into(),
                    ),
                    2 => (
                        StatusCode::ACCEPTED,
                        sonic_rs::to_string(
                            &sonic_rs::json!({"schema_version":1,"job_id":event.job_id}),
                        )
                        .unwrap(),
                    ),
                    _ => std::future::pending().await,
                }
            }
        }),
    );
    let receiver = receiver.route(
        "/healthy",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: bytes::Bytes| {
            let healthy = healthy.clone();
            async move {
                assert_eq!(headers["authorization"], "Bearer synthetic-healthy-only");
                let event: Completion = sonic_rs::from_slice(&body).unwrap();
                healthy.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::ACCEPTED,
                    sonic_rs::to_string(
                        &sonic_rs::json!({"schema_version":1,"job_id":event.job_id}),
                    )
                    .unwrap(),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/notice", listener.local_addr().unwrap());
    let healthy_endpoint = format!("http://{}/healthy", listener.local_addr().unwrap());
    let receiver_task = tokio::spawn(async move {
        axum::serve(listener, receiver).await.unwrap();
    });
    let mut cfg: ServiceConfig = sonic_rs::from_value(&sonic_rs::json!({
        "listen":"127.0.0.1:0","token_env":service_env,"state_directory":directory.path().join("state"),
        "output_directory":directory.path().join("outputs"), "profiles":{"verify":{"region":"jp","input":publication}},
    })).unwrap();
    cfg.completion_notifications = vec![completion_notify::Config {
        name: "consumer".into(),
        region: region::Region::Jp,
        endpoint,
        token_env: notice_env,
        timeout_seconds: 60,
        retry_seconds: 3600,
    }];
    cfg.completion_notifications
        .push(completion_notify::Config {
            name: "healthy".into(),
            region: region::Region::Jp,
            endpoint: healthy_endpoint,
            token_env: healthy_env,
            timeout_seconds: 1,
            retry_seconds: 1,
        });
    let mut invalid = cfg.clone();
    invalid.completion_notifications[0].token_env = invalid.token_env.clone();
    assert!(Service::open(invalid).is_err());
    let mut invalid = cfg.clone();
    invalid.completion_notifications[0].region = region::Region::En;
    assert!(Service::open(invalid).is_err());
    async fn request(
        service: &Service,
        method: &str,
        path: &str,
        authorized: bool,
        body: &str,
    ) -> (StatusCode, Vec<u8>) {
        let mut request = axum::http::Request::builder().method(method).uri(path);
        if authorized {
            request = request.header("authorization", "Bearer synthetic-service-only");
        }
        let response = service
            .router()
            .oneshot(
                request
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        (
            status,
            axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap()
                .to_vec(),
        )
    }
    let service = Service::open(cfg.clone()).unwrap();
    assert_eq!(
        request(
            &service,
            "GET",
            "/api/v1/completion-notifications",
            false,
            ""
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, bytes) = request(
        &service,
        "POST",
        "/api/v1/jobs",
        true,
        r#"{"region":"jp","profile":"verify","operation":"verify"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job: Job = sonic_rs::from_slice(&bytes).unwrap();
    let (stop, rx) = tokio::sync::watch::channel(false);
    let worker_service = service.clone();
    let worker = tokio::spawn(async move { worker_service.run_workers(rx).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (_, bytes) = request(
                &service,
                "GET",
                "/api/v1/completion-notifications",
                true,
                "",
            )
            .await;
            let text = String::from_utf8(bytes).unwrap();
            if text.contains("receiver_rejected")
                && healthy_hits.load(Ordering::SeqCst) == 1
                && text.contains("\"pending\":0")
            {
                assert!(text.contains("\"pending_events\":1"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let (_, prior) = request(
        &service,
        "GET",
        &format!("/api/v1/jobs/{}", job.id),
        true,
        "",
    )
    .await;
    let before: Job = sonic_rs::from_slice(&prior).unwrap();
    assert_eq!(before.status, crate::jobs::Status::Completed);
    stop.send(true).unwrap();
    worker.await.unwrap().unwrap();
    drop(service);
    // No recipient configured: keep persisted events visible and do not reroute them.
    let mut missing = cfg.clone();
    missing.completion_notifications.clear();
    let service = Service::open(missing).unwrap();
    let (_, bytes) = request(
        &service,
        "GET",
        "/api/v1/completion-notifications",
        true,
        "",
    )
    .await;
    assert!(String::from_utf8(bytes)
        .unwrap()
        .contains("\"unconfigured_deliveries\":1"));
    drop(service);
    cfg.completion_notifications[0].retry_seconds = 1;
    let service = Service::open(cfg.clone()).unwrap();
    let (stop, rx) = tokio::sync::watch::channel(false);
    let worker_service = service.clone();
    let worker = tokio::spawn(async move { worker_service.run_workers(rx).await });
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (_, bytes) = request(
                &service,
                "GET",
                "/api/v1/completion-notifications",
                true,
                "",
            )
            .await;
            let text = String::from_utf8(bytes).unwrap();
            if text.contains("\"pending_events\":0") {
                assert!(text.contains("\"attempts\":2"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    let (_, after) = request(
        &service,
        "GET",
        &format!("/api/v1/jobs/{}", job.id),
        true,
        "",
    )
    .await;
    assert_eq!(prior, after);
    let events = received.lock().await;
    assert_eq!(events.len(), 3);
    for event in events.iter() {
        assert_eq!(event.job_id, job.id);
        assert_eq!(event.completed_at, before.updated_at);
    }
    drop(events);
    // A receiver stalled for the entire request deadline must not delay service shutdown.
    let (status, _) = request(
        &service,
        "POST",
        "/api/v1/jobs",
        true,
        r#"{"region":"jp","profile":"verify","operation":"verify"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    tokio::time::timeout(Duration::from_secs(5), async {
        while attempts.load(Ordering::SeqCst) < 4 || healthy_hits.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    drop(service);
    let service = Service::open(cfg).unwrap();
    let (_, bytes) = request(
        &service,
        "GET",
        "/api/v1/completion-notifications",
        true,
        "",
    )
    .await;
    assert!(String::from_utf8(bytes)
        .unwrap()
        .contains("\"pending_events\":1"));
    receiver_task.abort();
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
    let certificate =
        reqwest::Certificate::from_pem(include_bytes!("../tests/fixtures/listener-cert.pem"))
            .unwrap();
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

#[tokio::test]
async fn raw_bundles_run_from_verified_download_with_filtered_scope_and_incremental_cache() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = root.path().join("downloads");
    enable_assets(&mut cfg, false);
    let catalog = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/keep.bundle", UNITY_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/debug.bundle", UNITY_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/sound.acb", CRI_PROVIDER),
        ],
        false,
    );
    let (client, fixture, upstream) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    // Minimal opaque byte fixtures meet the transport signature; raw-only must not decode them.
    for name in ["keep.bundle", "debug.bundle"] {
        fixture.assets.lock().unwrap().insert(
            name.into(),
            (StatusCode::OK, b"UnityFS\0synthetic-opaque-bundle".to_vec()),
        );
    }
    fixture.assets.lock().unwrap().insert(
        "sound.acb".into(),
        (StatusCode::OK, b"opaque-audio".to_vec()),
    );
    let input = client.fetch().await.unwrap();
    upstream.abort();
    for round in 0..2 {
        let output = root.path().join(format!("export-{round}"));
        let yaml = format!("input: {:?}\noutput: {:?}\nretain_outputs: true\ncache_directory: {:?}\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n  exclude: ['debug']\n", input, output, root.path().join("cache"));
        let export: crate::export::ExportConfig = yaml_serde::from_str(&yaml).unwrap();
        let summary = export.run().await.unwrap();
        assert!(summary.complete);
        assert!(!summary.full_catalog && !summary.full_export);
        assert_eq!(
            (
                summary.input_files,
                summary.catalog_files,
                summary.output_files
            ),
            (1, 3, 1)
        );
        assert_eq!(summary.cache_hits, round);
        assert_eq!(
            std::fs::read(output.join("00000/raw/keep.bundle")).unwrap(),
            b"UnityFS\0synthetic-opaque-bundle"
        );
        crate::export_verify::verify(&output, region::Region::Jp)
            .await
            .unwrap();
    }
    let yaml = format!(
        "input: {:?}\noutput: {:?}\nraw_bundles: {{mode: only, include: ['not-present']}}\n",
        input,
        root.path().join("empty")
    );
    let export: crate::export::ExportConfig = yaml_serde::from_str(&yaml).unwrap();
    assert!(matches!(export.run().await, Err(Error::Selection)));
}

#[tokio::test]
async fn download_progress_reports_verified_batches_before_completion_and_resets_on_retry() {
    let output = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = output.path().into();
    enable_assets(&mut cfg, false);
    cfg.assets.as_mut().unwrap().concurrency = 1;
    let catalog = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b", CRI_PROVIDER),
        ],
        false,
    );
    let (mut client, fixture, server) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    for (name, data) in [("a", b"first".as_slice()), ("b", b"second".as_slice())] {
        fixture
            .assets
            .lock()
            .unwrap()
            .insert(name.into(), (StatusCode::OK, data.to_vec()));
    }
    fixture.stalled_assets.lock().unwrap().insert("b".into());
    let (tx, mut rx) = tokio::sync::watch::channel(jobs::Progress::default());
    client.set_download_progress(tx);
    {
        let work = client.fetch();
        tokio::pin!(work);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                tokio::select! {
                    result = &mut work => panic!("stalled download completed: {}", result.is_ok()),
                    result = rx.changed() => {
                        result.unwrap();
                        let p = rx.borrow().clone();
                        if p.completed == 1 {
                            assert_eq!(p.phase, "download");
                            assert_eq!(p.total, Some(2));
                            assert_eq!(p.bytes, 5);
                            assert_eq!(p.failed, 0);
                            break;
                        }
                    }
                }
            }
        })
        .await
        .unwrap();
        // Dropping an incomplete fetch must not publish partial input.
    }
    let leftovers: Vec<_> = std::fs::read_dir(output.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    fixture.stalled_assets.lock().unwrap().clear();
    let path = client.fetch().await.unwrap();
    assert_eq!(verify::verify(&path).await.unwrap().asset_files_verified, 2);
    let p = rx.borrow().clone();
    assert_eq!((p.completed, p.total, p.bytes), (2, Some(2), 11));
    // Failure before a plan exists cannot retain counters from a previous run.
    let token = std::env::var(&client.config.internal_token_env).unwrap();
    std::env::remove_var(&client.config.internal_token_env);
    assert!(matches!(client.fetch().await, Err(Error::Preflight)));
    let p = rx.borrow().clone();
    assert_eq!((p.completed, p.total, p.bytes), (0, None, 0));
    std::env::set_var(&client.config.internal_token_env, token);
    server.abort();
}

// ---- Global (HK/EN/KR) layout -------------------------------------------------------------
// Synthetic only: catalogs come from `catalog_fixture`, bundles from the synthetic CTR vector,
// hashes are arbitrary hex strings. No game data or keys.
const GLOBAL_BASE_HASH: &str = "0123456789abcdef0123456789abcdef";
const GLOBAL_LOCALE_HASH: &str = "fedcba9876543210fedcba9876543210";
fn global_config(region: region::Region, root: &str) -> Config {
    let mut cfg = config();
    cfg.region = region;
    cfg.client_version = "1.0.1".into();
    cfg.cdn_roots = BTreeMap::from([(
        root.into(),
        CdnAuth {
            authorization: CdnAuthorization::None,
            username_env: String::new(),
            credential_env: String::new(),
        },
    )]);
    cfg
}
fn global_snapshot(region: region::Region, root: &str) -> SnapshotResponse {
    let mut s = snapshot();
    s.snapshot.schema_version = 3;
    s.snapshot.region = Some(region);
    s.snapshot.platform = "Android".into();
    s.snapshot.client_version = "1.0.1".into();
    s.snapshot.protocol_version = "1.0.1".into();
    s.snapshot.resource_version = "1.0.0.104".into();
    s.snapshot.platform_hash = GLOBAL_BASE_HASH.into();
    s.snapshot.effective_cdn_root = root.into();
    s.snapshot.credential_ref = String::new();
    s.snapshot.catalog_layout = Some(CatalogLayout::Global);
    s.snapshot.catalog_url = Some(format!("{root}/asset/Android/catalog_1.0.0.104.bin"));
    s.snapshot.bundle_base_url = Some(format!("{root}/asset/Android"));
    s.snapshot.cdn_authorization = Some(CdnAuthorization::None);
    s
}
type GlobalFiles = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;
type GlobalSeen = Arc<Mutex<Vec<(String, Option<String>)>>>;
type GlobalReplacement = Arc<Mutex<Option<(String, Vec<u8>)>>>;
#[derive(Clone)]
struct GlobalCdn {
    snapshot: Arc<Mutex<SnapshotResponse>>,
    files: GlobalFiles,
    /// (path, Authorization header if any) for every CDN request.
    seen: GlobalSeen,
    /// Replaces one file after the first catalog `.bin` response (same-version replacement).
    after_catalog: GlobalReplacement,
}
async fn serve_global(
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
            include_bytes!("../tests/fixtures/bundle-prefix.bin").to_vec(),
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
fn global_catalog() -> Vec<u8> {
    catalog_fixture(
        &[
            (
                "https://dummy.net/asset/Android/fixture.bundle",
                CRYPT_PROVIDER,
            ),
            (
                "https://dummy.net/asset/Android/plain.bundle",
                UNITY_PROVIDER,
            ),
            ("https://dummy.net/asset/Android/sound.acb", CRI_PROVIDER),
            (
                "{UnityEngine.AddressableAssets.Addressables.RuntimePath}/Android/local.bundle",
                CRYPT_PROVIDER,
            ),
        ],
        true,
    )
}

#[test]
fn global_snapshot_policy_derives_layout_urls_and_rejects_substitution() {
    let root = "https://l14-prod-sg-patch-sirius.bilibiligame.net/prod/kr_fixture";
    let cfg = global_config(region::Region::Kr, root);
    assert!(cfg.validate().is_ok());
    let now = Utc::now();
    let valid = global_snapshot(region::Region::Kr, root);
    let target = valid.target(&cfg, now).unwrap();
    assert_eq!(target.layout, CatalogLayout::Global);
    assert_eq!(
        target.catalog_url,
        format!("{root}/asset/Android/catalog_1.0.0.104.bin")
    );
    assert_eq!(
        target.hash_url.as_deref(),
        Some(format!("{root}/asset/Android/catalog_1.0.0.104.hash").as_str())
    );
    assert_eq!(target.bundle_base_url, format!("{root}/asset/Android"));
    assert_eq!(
        target.remote_placeholder.as_deref(),
        Some("https://dummy.net/asset/Android")
    );
    assert_eq!(target.authorization, CdnAuthorization::None);
    // Locale selection derives the localized catalog and hash; the bundle directory is shared.
    for locale in CATALOG_LOCALES {
        let mut localized = cfg.clone();
        localized.catalog_locale = Some((*locale).into());
        assert!(localized.validate().is_ok());
        let t = valid.target(&localized, now).unwrap();
        assert_eq!(
            t.catalog_url,
            format!("{root}/asset/Android/catalog_1.0.0.104_{locale}.bin")
        );
        assert_eq!(
            t.hash_url.unwrap(),
            format!("{root}/asset/Android/catalog_1.0.0.104_{locale}.hash")
        );
        assert_eq!(t.bundle_base_url, target.bundle_base_url);
    }
    for bad in ["ja", "", "zh-hant", "../en", "en/../ko"] {
        let mut localized = cfg.clone();
        localized.catalog_locale = Some(bad.into());
        assert!(localized.validate().is_err(), "{bad}");
    }
    for case in 0..14 {
        let mut s = valid.clone();
        match case {
            0 => s.snapshot.catalog_url = Some("https://evil.example/asset/Android/c.bin".into()),
            1 => {
                s.snapshot.catalog_url = Some(format!("{root}/asset/Android/catalog_1.0.0.105.bin"))
            }
            2 => s.snapshot.bundle_base_url = Some(format!("{root}/asset")),
            3 => s.snapshot.catalog_layout = Some(CatalogLayout::Jp),
            4 => s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic),
            5 => s.snapshot.credential_ref = "SIRIUS_ANY_SECRET".into(),
            6 => s.snapshot.platform_hash = "h1".into(),
            7 => s.snapshot.platform_hash = GLOBAL_BASE_HASH.to_uppercase(),
            8 => s.snapshot.catalog_url = None,
            9 => s.snapshot.cdn_authorization = None,
            10 => s.snapshot.schema_version = 2,
            11 => s.snapshot.effective_cdn_root = "https://other.example/prod/kr_x".into(),
            12 => s.snapshot.region = Some(region::Region::En),
            _ => s.snapshot.resource_version = "..".into(),
        }
        assert!(
            matches!(s.target(&cfg, now), Err(Error::Snapshot)),
            "case {case}"
        );
    }
    // A Basic root cannot be made anonymous by a snapshot (or the reverse).
    let mut basic = cfg.clone();
    basic.cdn_roots.insert(
        root.into(),
        CdnAuth {
            authorization: CdnAuthorization::Basic,
            username_env: "U".into(),
            credential_env: "P".into(),
        },
    );
    assert!(valid.target(&basic, now).is_err());
    let mut s = valid.clone();
    s.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    s.snapshot.credential_ref = "P".into();
    assert!(s.target(&basic, now).is_ok());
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
    // A JP-layout snapshot never satisfies a Global region, and a Global one never JP.
    let mut jp_snapshot = snapshot();
    jp_snapshot.snapshot.observed_at = now;
    jp_snapshot.snapshot.schema_version = 3;
    jp_snapshot.snapshot.region = Some(region::Region::Jp);
    jp_snapshot.snapshot.catalog_layout = Some(CatalogLayout::Global);
    jp_snapshot.snapshot.cdn_authorization = Some(CdnAuthorization::Basic);
    jp_snapshot.snapshot.catalog_url =
        Some("https://static.example/asset/iOS/catalog_r1.bin".into());
    jp_snapshot.snapshot.bundle_base_url = Some("https://static.example/asset/iOS".into());
    assert!(jp_snapshot.target(&config(), now).is_err());
    // Schema 3 with JP layout is the same URL scheme as schema 2.
    jp_snapshot.snapshot.catalog_layout = Some(CatalogLayout::Jp);
    jp_snapshot.snapshot.catalog_url =
        Some("https://static.example/asset/r1/iOS/h1/catalog_main.bin".into());
    jp_snapshot.snapshot.bundle_base_url = Some("https://static.example/asset/r1/iOS/h1".into());
    assert_eq!(
        jp_snapshot.catalog_url(&config(), now).unwrap(),
        "https://static.example/asset/r1/iOS/h1/catalog_main.bin"
    );
    // Schema 1/2 must not carry schema-3 fields.
    let mut two = snapshot();
    two.snapshot.observed_at = now;
    two.snapshot.schema_version = 2;
    two.snapshot.region = Some(region::Region::Jp);
    assert!(two.target(&config(), now).is_ok());
    two.snapshot.catalog_layout = Some(CatalogLayout::Jp);
    assert!(two.target(&config(), now).is_err());
}

#[test]
fn global_placeholder_maps_only_dummy_net_and_rejects_other_absolute_hosts() {
    use crate::catalog::Catalog;
    let base = "https://cdn.example/prod/hk_x/asset/Android";
    let placeholder = Some("https://dummy.net/asset/Android");
    let plan = Catalog::parse(&global_catalog())
        .unwrap()
        .plan_with(base, placeholder)
        .unwrap();
    assert_eq!(
        plan.assets
            .iter()
            .map(|a| (a.relative_path.as_str(), a.provider))
            .collect::<Vec<_>>(),
        [
            ("fixture.bundle", assets::Provider::EncryptedBundle),
            ("plain.bundle", assets::Provider::UnityBundle),
            ("sound.acb", assets::Provider::Cri)
        ]
    );
    assert_eq!(plan.embedded_locations, 1);
    // Without the Global placeholder (JP), dummy.net ids are rejected as before.
    assert!(matches!(
        Catalog::parse(&global_catalog()).unwrap().plan(base),
        Err(Error::AssetPath)
    ));
    for id in [
        "https://evil.example/asset/Android/a.bundle",
        "https://dummy.net.evil.example/asset/Android/a.bundle",
        "https://dummy.net:443/asset/Android/a.bundle",
        "http://dummy.net/asset/Android/a.bundle",
        "https://user@dummy.net/asset/Android/a.bundle",
        "https://dummy.net/asset/iOS/a.bundle",
        "https://dummy.net/asset/AndroidX/a.bundle",
        "https://dummy.net/asset/Android",
        "https://dummy.net/asset/Android/",
        "https://dummy.net/asset/Android/../a.bundle",
        "https://dummy.net/asset/Android//a.bundle",
        "https://dummy.net/asset/Android/a.bundle?x=1",
        "https://DUMMY.NET/asset/Android/a.bundle",
    ] {
        assert!(
            matches!(
                Catalog::parse(&catalog_fixture(&[(id, CRYPT_PROVIDER)], false))
                    .unwrap()
                    .plan_with(base, placeholder),
                Err(Error::AssetPath)
            ),
            "{id}"
        );
    }
}

#[tokio::test]
async fn global_download_verify_and_export_are_anonymous_on_the_global_layout() {
    for region in [region::Region::Hk, region::Region::En, region::Region::Kr] {
        let root = tempfile::tempdir().unwrap();
        let mut cfg = global_config(region, "https://placeholder.example");
        cfg.output = root.path().join("downloads");
        enable_assets(&mut cfg, true);
        let (client, cdn, task) =
            serve_global(cfg, &[("catalog_1.0.0.104.bin", global_catalog())]).await;
        let path = client.fetch().await.unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with(&format!("catalog-{}-Android-", region.name())),
            "{name}"
        );
        assert!(std::fs::read(path.join("assets/fixture.bundle"))
            .unwrap()
            .starts_with(b"UnityFS\0"));
        let receipt: Receipt =
            sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
        let base = format!("{}/asset/Android", receipt.snapshot.effective_cdn_root);
        assert_eq!(receipt.catalog_layout, Some(CatalogLayout::Global));
        assert_eq!(receipt.bundle_base_url.as_deref(), Some(base.as_str()));
        assert_eq!(receipt.catalog_url, format!("{base}/catalog_1.0.0.104.bin"));
        assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_BASE_HASH));
        assert_eq!(receipt.catalog_locale, None);
        assert_eq!(receipt.update.as_ref().unwrap().assets.len(), 3);
        {
            let seen = cdn.seen.lock().unwrap();
            assert_eq!(
                seen.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
                [
                    "catalog_1.0.0.104.hash",
                    "catalog_1.0.0.104.bin",
                    "fixture.bundle",
                    "plain.bundle",
                    "sound.acb",
                    "catalog_1.0.0.104.hash"
                ]
            );
            assert!(seen.iter().all(|(_, auth)| auth.is_none()));
        }
        let text = std::fs::read_to_string(path.join("receipt.json")).unwrap();
        assert!(!text.contains("internal-fixture") && !text.contains("dummy.net"));
        // Offline verification uses the stored bundle base, not string stripping.
        let report = crate::verify::verify(&path).await.unwrap();
        assert_eq!(report.region, region);
        assert_eq!(report.asset_files_verified, 3);
        assert_eq!(report.decrypted_bundles, 1);
        assert_eq!(report.platform_hash, GLOBAL_BASE_HASH);
        // Raw export (no media tools) plans the same Global graph and verifies per region.
        let output = root.path().join("export");
        let yaml = format!(
            "input: {path:?}\noutput: {output:?}\nretain_outputs: true\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n"
        );
        let export: crate::export::ExportConfig = yaml_serde::from_str(&yaml).unwrap();
        let summary = export.run().await.unwrap();
        assert!(summary.complete);
        assert_eq!(summary.catalog_files, 3);
        crate::export_verify::verify(&output, region).await.unwrap();
        assert!(crate::export_verify::verify(&output, region::Region::Jp)
            .await
            .is_err());
        // A tampered bundle base (or a JP-style reinterpretation) fails verification.
        for tamper in 0..3 {
            let mut value: Receipt = sonic_rs::from_str(&text).unwrap();
            match tamper {
                0 => value.bundle_base_url = Some("https://evil.example/asset/Android".into()),
                1 => value.bundle_base_url = None,
                _ => value.catalog_layout = None,
            }
            std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
            assert!(crate::verify::verify(&path).await.is_err(), "{tamper}");
        }
        std::fs::write(path.join("receipt.json"), &text).unwrap();
        assert!(crate::verify::verify(&path).await.is_ok());
        task.abort();
    }
}

#[tokio::test]
async fn global_locale_profile_downloads_the_localized_catalog_and_pins_its_hash() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = global_config(region::Region::Kr, "https://placeholder.example");
    cfg.output = root.path().join("downloads");
    cfg.catalog_locale = Some("ko".into());
    enable_assets(&mut cfg, true);
    let localized = catalog_fixture(
        &[("https://dummy.net/asset/Android/sound.acb", CRI_PROVIDER)],
        false,
    );
    let (client, cdn, task) = serve_global(
        cfg,
        &[
            ("catalog_1.0.0.104.bin", global_catalog()),
            ("catalog_1.0.0.104_ko.bin", localized.clone()),
            (
                "catalog_1.0.0.104_ko.hash",
                GLOBAL_LOCALE_HASH.as_bytes().to_vec(),
            ),
        ],
    )
    .await;
    let path = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("catalog_main.bin")).unwrap(),
        localized
    );
    let receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt.catalog_locale.as_deref(), Some("ko"));
    assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_LOCALE_HASH));
    // The API's platform hash (base catalog) stays the job identity.
    assert_eq!(receipt.snapshot.platform_hash, GLOBAL_BASE_HASH);
    assert!(receipt
        .catalog_url
        .ends_with("/asset/Android/catalog_1.0.0.104_ko.bin"));
    assert_eq!(
        cdn.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>(),
        [
            "catalog_1.0.0.104_ko.hash",
            "catalog_1.0.0.104_ko.bin",
            "sound.acb",
            "catalog_1.0.0.104_ko.hash"
        ]
    );
    assert_eq!(
        crate::verify::verify(&path)
            .await
            .unwrap()
            .asset_files_verified,
        1
    );
    // The locale is part of the verified receipt identity.
    let mut value = receipt;
    value.catalog_locale = Some("en".into());
    std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
    assert!(crate::verify::verify(&path).await.is_err());
    task.abort();
}

#[tokio::test]
async fn global_hash_mismatch_replacement_or_foreign_hosts_never_publish() {
    for case in 0..4 {
        let root = tempfile::tempdir().unwrap();
        let mut cfg = global_config(region::Region::Hk, "https://placeholder.example");
        cfg.output = root.path().join("downloads");
        enable_assets(&mut cfg, true);
        let catalog = if case == 2 {
            catalog_fixture(
                &[(
                    "https://evil.example/asset/Android/fixture.bundle",
                    CRYPT_PROVIDER,
                )],
                false,
            )
        } else {
            global_catalog()
        };
        let (client, cdn, task) = serve_global(cfg, &[("catalog_1.0.0.104.bin", catalog)]).await;
        match case {
            // The CDN's base hash differs from the API snapshot: stop before the catalog.
            0 => {
                cdn.files.lock().unwrap().insert(
                    "catalog_1.0.0.104.hash".into(),
                    GLOBAL_LOCALE_HASH.as_bytes().to_vec(),
                );
            }
            // Same version, catalog replaced during the run: the final hash check fails.
            1 => {
                *cdn.after_catalog.lock().unwrap() = Some((
                    "catalog_1.0.0.104.hash".into(),
                    GLOBAL_LOCALE_HASH.as_bytes().to_vec(),
                ));
            }
            2 => {}
            // A malformed `.hash` body is rejected.
            _ => {
                cdn.files
                    .lock()
                    .unwrap()
                    .insert("catalog_1.0.0.104.hash".into(), b"<html>".to_vec());
            }
        }
        let result = client.fetch().await;
        match case {
            0 | 1 => assert!(matches!(result, Err(Error::Snapshot)), "{case}"),
            2 => assert!(matches!(result, Err(Error::AssetPath)), "{case}"),
            _ => assert!(matches!(result, Err(Error::Catalog)), "{case}"),
        }
        let seen: Vec<_> = cdn
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        match case {
            0 | 3 => assert_eq!(seen, ["catalog_1.0.0.104.hash"], "{case}"),
            2 => assert_eq!(
                seen,
                ["catalog_1.0.0.104.hash", "catalog_1.0.0.104.bin"],
                "{case}"
            ),
            _ => {}
        }
        let published = std::fs::read_dir(root.path().join("downloads"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(published, 0, "{case}");
        task.abort();
    }
}

#[test]
fn receipts_written_before_explicit_bundle_bases_still_verify_as_jp() {
    // A 1.2.0 JP receipt: no layout, no bundle base; the base comes from the catalog URL.
    let old = format!(
        r#"{{"snapshot":{},"catalog_url":"https://static.example/asset/r1/iOS/h1/catalog_main.bin","bytes":1,"sha256":"{}","downloaded_at":"{}"}}"#,
        sonic_rs::to_string(&snapshot().snapshot).unwrap(),
        "a".repeat(64),
        Utc::now().to_rfc3339()
    );
    let receipt: Receipt = sonic_rs::from_str(&old).unwrap();
    assert_eq!(
        receipt.remote().unwrap(),
        ("https://static.example/asset/r1/iOS/h1".to_string(), None)
    );
    // New JP receipts store the same base explicitly and it must agree.
    let mut explicit: Receipt = sonic_rs::from_str(&old).unwrap();
    explicit.catalog_layout = Some(CatalogLayout::Jp);
    explicit.bundle_base_url = Some("https://static.example/asset/r1/iOS/h1".into());
    assert!(explicit.remote().is_ok());
    explicit.bundle_base_url = Some("https://static.example/asset/r2/iOS/h1".into());
    assert!(explicit.remote().is_err());
    explicit.bundle_base_url = None;
    explicit.catalog_locale = Some("en".into());
    assert!(explicit.remote().is_err());
    // A Global receipt without its explicit base is never guessed.
    let mut global: Receipt = sonic_rs::from_str(&old).unwrap();
    global.catalog_layout = Some(CatalogLayout::Global);
    assert!(global.remote().is_err());
}

/// Every shipped example document decodes with its own type (unknown fields rejected) and,
/// where validation needs no files or secrets, passes it. Global examples are checked below.
#[test]
fn shipped_root_examples_parse_and_validate() {
    let download: Config =
        yaml_serde::from_str(include_str!("../sirius-asset-config.example.yaml")).unwrap();
    assert_eq!(download.region, region::Region::Jp);
    assert!(download
        .cdn_roots
        .values()
        .all(|auth| auth.authorization == CdnAuthorization::Basic));
    download.validate().unwrap();

    let export: export::ExportConfig =
        yaml_serde::from_str(include_str!("../export-config.example.yaml")).unwrap();
    export.validate().unwrap();

    let storage: storage::Config =
        yaml_serde::from_str(include_str!("../storage-config.example.yaml")).unwrap();
    storage.validate().unwrap();

    let publish: storage::Command =
        yaml_serde::from_str(include_str!("../publish-config.example.yaml")).unwrap();
    assert_eq!(publish.region, region::Region::Jp);
    publish.storage.validate().unwrap();

    let service: service::ServiceConfig =
        yaml_serde::from_str(include_str!("../sirius-service-config.example.yaml")).unwrap();
    let profile = &service.profiles["jp-full"];
    assert_eq!(profile.region, region::Region::Jp);
    assert!(profile.download_config.is_some() && profile.export_config.is_some());
    assert!(profile.storage_config.is_none() && profile.input.is_none());
}

#[test]
fn global_examples_are_anonymous_and_accept_their_catalog_locale() {
    for (name, source, locale) in [
        ("hk", include_str!("../docs/examples/hk.yaml"), "zh-Hant"),
        ("en", include_str!("../docs/examples/en.yaml"), "en"),
        ("kr", include_str!("../docs/examples/kr.yaml"), "ko"),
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
