//! Resource downloads: decryption, limits, retries, concurrency, cancellation and progress.
use super::upstream::{enable_assets, serve};
use crate::{crypt::BundleKey, jobs, tests::config, Error};
use axum::http::StatusCode;
use sirius_asset_catalog::{verify, Receipt, SnapshotResponse};
use sirius_asset_testkit::{
    catalog::{catalog, catalog_fixture, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    fixtures,
};
use std::{sync::Arc, time::Duration};

#[test]
fn bundle_ctr_matches_independent_openssl_vector_and_preserves_tail() {
    let key = BundleKey::from_hex("000102030405060708090a0b0c0d0e0f", "1011121314151617").unwrap();
    let raw = fixtures::BUNDLE_PREFIX;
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
            (StatusCode::OK, fixtures::BUNDLE_PREFIX.to_vec()),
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
