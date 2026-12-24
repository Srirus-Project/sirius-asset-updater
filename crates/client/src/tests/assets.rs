//! Resource downloads: decryption, limits, retries, concurrency, cancellation and progress.
use super::{
    config,
    upstream::{assets, Upstream},
};
use crate::{crypt::BundleKey, Progress};
use sirius_asset_catalog::{verify, Receipt, Versions};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_files::lock::Guard;
use sirius_asset_testkit::{
    bundle,
    catalog::{catalog, catalog_fixture, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    fixtures,
};
use std::{path::Path, time::Duration};

/// Servers whose catalog names the resources of `provider`, and a client that writes to `output`.
async fn serve(output: &Path, provider: &str, names: &[&str], decrypt: bool) -> Upstream {
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.into();
    upstream.enable_assets(decrypt);
    let ids: Vec<_> = names
        .iter()
        .map(|name| format!("{{Fwk.Resource.RemoteAssetDir}}/{name}"))
        .collect();
    let entries: Vec<_> = ids.iter().map(|id| (id.as_str(), provider)).collect();
    upstream.put_catalog(catalog_fixture(&entries, false));
    upstream
}

#[test]
fn bundle_ctr_matches_independent_openssl_vector_and_preserves_tail() {
    let key = BundleKey::from_hex(bundle::KEY_HEX, bundle::NONCE_SEED_HEX).unwrap();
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
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = dir.path().into();
    upstream.enable_assets(true);
    upstream.put_catalog(catalog_fixture(
        &[
            (
                "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
                CRYPT_PROVIDER,
            ),
            ("{Fwk.Resource.RemoteAssetDir}/plain.bundle", UNITY_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/sound.acb", CRI_PROVIDER),
        ],
        true,
    ));
    upstream.cdn.put("fixture.bundle", fixtures::BUNDLE_PREFIX);
    upstream.cdn.put("plain.bundle", "UnityFS\0plain");
    upstream.cdn.put("sound.acb", "@UTFsynthetic");
    let path = upstream.client().fetch().await.unwrap();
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
    assert_eq!(upstream.api_calls(), ["snapshot", "snapshot"]);
    assert_eq!(upstream.cdn.requested().len(), 4);
    upstream.check_scopes();
    assert!(path.join("locations.json").exists());
}

#[tokio::test]
async fn resource_failure_or_version_change_never_publishes_partial_tree() {
    for case in 0..6 {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("previous-success")).unwrap();
        let mut upstream = serve(dir.path(), CRYPT_PROVIDER, &["fixture.bundle"], case == 2).await;
        if case == 3 {
            upstream.config.assets.as_mut().unwrap().max_file_bytes = 8;
        }
        let status = match case {
            0 => 403,
            4 => 302,
            5 => 206,
            _ => 200,
        };
        let bytes = "not a valid encrypted bundle";
        upstream.cdn.answer("fixture.bundle", status, bytes);
        if case == 1 {
            let api = upstream.api.clone();
            upstream.cdn.on_request("fixture.bundle", move || {
                api.update(|snapshot| snapshot.resource_version = "r2".into());
            });
        }
        let result = upstream.client().fetch().await;
        assert!(result.is_err(), "case {case}");
        assert_eq!(upstream.downloads("fixture.bundle"), 1, "case {case}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(dir.path().join("previous-success").is_dir());
    }
}

#[tokio::test]
async fn asset_retry_is_bounded_and_total_budget_is_enforced() {
    for retry in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut upstream = serve(dir.path(), CRI_PROVIDER, &["one", "two"], false).await;
        let assets = upstream.config.assets.as_mut().unwrap();
        assets.max_file_bytes = 8;
        assets.max_total_bytes = 8;
        for name in ["one", "two"] {
            let status = if retry { 503 } else { 200 };
            upstream.cdn.answer(name, status, vec![0; 8]);
        }
        let error = upstream.client().fetch().await.unwrap_err();
        if retry {
            assert!(matches!(error, Error::Status(503)));
        } else {
            assert!(matches!(error, Error::Size));
        }
        assert_eq!(upstream.downloads("one"), if retry { 3 } else { 1 });
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn invalid_decryption_key_fails_before_any_request() {
    let mut upstream = Upstream::start(Region::Jp).await;
    let bad = upstream.secret("BUNDLE_KEY", "bad");
    let assets = upstream.enable_assets(true);
    assets.decrypt.as_mut().unwrap().key_hex_env = bad;
    upstream.put_catalog(catalog());
    assert!(matches!(
        upstream.client().fetch().await,
        Err(Error::Preflight)
    ));
    assert!(upstream.api.requests().is_empty() && upstream.cdn.requests().is_empty());
}

#[tokio::test]
async fn cancellation_during_asset_body_removes_staging_preserves_complete_cache_and_releases_lock()
{
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut upstream = serve(output.path(), CRI_PROVIDER, &["a", "b"], false).await;
    upstream.config.assets.as_mut().unwrap().cache_directory = Some(cache.path().into());
    upstream.cdn.put("a", "complete");
    upstream.cdn.put("b", "partial");
    upstream.cdn.stall("b", true);
    let client = upstream.client();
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
    assert!(Guard::acquire(cache.path()).is_ok());
}

#[tokio::test]
async fn concurrent_downloads_overlap_and_respect_total_budget() {
    for (total, success) in [(24, true), (16, false)] {
        let dir = tempfile::tempdir().unwrap();
        let names: &[_] = if success {
            &["a", "b"]
        } else {
            &["a", "b", "c"]
        };
        let mut upstream = serve(dir.path(), CRI_PROVIDER, names, false).await;
        let assets = upstream.config.assets.as_mut().unwrap();
        assets.concurrency = 2;
        assets.max_file_bytes = 8;
        assets.max_total_bytes = total;
        upstream.cdn.answer_together(&["a", "b"]);
        for name in ["a", "b", "c"] {
            upstream.cdn.put(name, "@UTFtest");
        }
        let result = tokio::time::timeout(Duration::from_secs(3), upstream.client().fetch())
            .await
            .expect("two requests must overlap");
        if success {
            let report = verify::verify(&result.unwrap()).await.unwrap();
            assert_eq!(report.asset_files_verified, 2);
        } else {
            assert!(matches!(result, Err(Error::Size)));
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        assert_eq!(upstream.downloads("c"), 0);
    }
    let mut cfg = config();
    cfg.assets = Some(assets(None));
    assert!(cfg.validate().is_ok());
    for n in [0, 17] {
        cfg.assets.as_mut().unwrap().concurrency = n;
        assert!(cfg.validate().is_err());
    }
}

#[tokio::test]
async fn crypt_provider_preserves_plaintext_builtin_bundles_and_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("published");
    let mut upstream = serve(&output, CRYPT_PROVIDER, &["builtin.bundle"], true).await;
    let assets = upstream.config.assets.as_mut().unwrap();
    assets.cache_directory = Some(dir.path().join("cache"));
    let raw = "UnityFS\0synthetic-plaintext";
    upstream.cdn.put("builtin.bundle", raw);
    let client = upstream.client();
    for expected_hits in [0, 1] {
        let output = client.fetch().await.unwrap();
        assert_eq!(
            std::fs::read(output.join("assets/builtin.bundle")).unwrap(),
            raw.as_bytes()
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
}

#[tokio::test]
async fn download_progress_reports_verified_batches_before_completion_and_resets_on_retry() {
    let output = tempfile::tempdir().unwrap();
    let upstream = serve(output.path(), CRI_PROVIDER, &["a", "b"], false).await;
    upstream.cdn.put("a", "first");
    upstream.cdn.put("b", "second");
    upstream.cdn.stall("b", true);
    let (tx, mut rx) = tokio::sync::watch::channel(Progress::default());
    let mut client = upstream.client();
    client.set_download_progress(tx);
    let expected = Versions {
        resource_version: "r1".into(),
        client_version: "1.0.4".into(),
        protocol_version: "1.0.4".into(),
    };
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
                            assert_eq!(p.versions, Some(expected.clone()));
                            assert_eq!(p.total, Some(2));
                            assert_eq!(p.bytes, 5);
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
    upstream.cdn.stall("b", false);
    let path = client.fetch().await.unwrap();
    assert_eq!(verify::verify(&path).await.unwrap().asset_files_verified, 2);
    let p = rx.borrow().clone();
    assert_eq!((p.completed, p.total, p.bytes), (2, Some(2), 11));
    assert_eq!(p.versions, Some(expected));
    // Failure before a plan exists cannot retain counters from a previous run.
    std::env::remove_var(&client.config.internal_token_env);
    assert!(matches!(client.fetch().await, Err(Error::Preflight)));
    let p = rx.borrow().clone();
    assert_eq!(p, Progress::default());
}
