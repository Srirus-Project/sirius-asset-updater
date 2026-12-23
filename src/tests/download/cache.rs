//! The download cache: identity, reuse, repair and its writer lock.
use super::upstream::{enable_assets, serve};
use crate::{
    assets, cache,
    test_support::{
        catalog::{catalog_fixture, CRI_PROVIDER, CRYPT_PROVIDER},
        fixtures,
    },
    tests::config,
    Error, Receipt, SnapshotResponse,
};
use axum::http::StatusCode;
use chrono::Utc;
use sha2::{Digest, Sha256};
use sirius_asset_files::digest;
use std::time::Duration;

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
    let url = snapshot
        .catalog_url(&client.config.expected(), Utc::now())
        .unwrap();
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
    let raw = fixtures::BUNDLE_PREFIX;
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
    let url = snapshot
        .catalog_url(&client.config.expected(), Utc::now())
        .unwrap();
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

#[tokio::test]
async fn restore_accepts_only_the_recorded_bytes_within_the_limit() {
    let temp = tempfile::tempdir().unwrap();
    let (root, source) = (temp.path().join("cache"), temp.path().join("source"));
    std::fs::write(&source, b"0123456789").unwrap();
    let downloaded = digest::file(&source, digest::Expect::Any).await.unwrap();
    let pending = cache::Pending::prepare(&root, "id", &source, &downloaded).await;
    pending.unwrap().commit().await.unwrap();
    let target = temp.path().join("restored");
    let restore = |limit| cache::restore(&root, "id", &target, limit);

    assert_eq!(restore(10).await.unwrap(), Some(downloaded.clone()));
    assert_eq!(std::fs::read(&target).unwrap(), b"0123456789");
    assert_eq!(restore(9).await.unwrap(), None);
    let other = cache::restore(&root, "other", &target, 10).await;
    assert_eq!(other.unwrap(), None);

    let data = root.join("id/data");
    for damaged in ["012345678", "01234567890", "0123456780"] {
        std::fs::write(&data, damaged).unwrap();
        assert_eq!(restore(10).await.unwrap(), None, "{damaged}");
    }
    std::fs::write(&data, b"0123456789").unwrap();
    let metadata = root.join("id/metadata.json");
    let valid = std::fs::read_to_string(&metadata).unwrap();
    for (size, accepted) in [(4096, true), (4097, false)] {
        std::fs::write(&metadata, format!("{valid:size$}")).unwrap();
        let restored = restore(10).await.unwrap();
        assert_eq!(restored.is_some(), accepted, "{size}");
    }
    let empty = valid.replace("10", "0");
    for damaged in ["", "{}", &empty] {
        std::fs::write(&metadata, damaged).unwrap();
        assert_eq!(restore(10).await.unwrap(), None, "{damaged}");
    }
}
