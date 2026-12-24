//! The download cache: identity, reuse, repair and its writer lock.
use super::{
    files,
    upstream::{self, Upstream},
};
use crate::{
    cache::{self, Cache, Scope},
    AssetConfig,
};
use sirius_asset_catalog::{Asset, Content, Receipt};
use sirius_asset_core::{provider::Provider, region::Region, Error};
use sirius_asset_files::{digest, lock::Guard};
use sirius_asset_testkit::{
    catalog::{catalog_fixture, CRI_PROVIDER, CRYPT_PROVIDER},
    fixtures,
    log::Capture,
    snapshot::JP_BUNDLES,
};

/// A JP download from the CDN `root` with this digest of its catalog.
fn scope(root: &str, catalog_sha256: &str) -> Scope {
    Scope {
        region: "jp",
        environment: "release".into(),
        platform: "iOS",
        cdn_root: root.into(),
        catalog_url: format!("{root}{JP_BUNDLES}/catalog_main.bin"),
        catalog_sha256: catalog_sha256.into(),
    }
}

/// A resource whose content is unknown unless its catalog describes it.
fn asset(relative: &str, provider: Provider, content: Option<Content>) -> Asset {
    Asset {
        relative_path: relative.into(),
        provider,
        locations: Vec::new(),
        content,
    }
}

/// The entry of a resource without a content in the cache of a JP download.
fn entry(upstream: &Upstream, catalog: &[u8], relative: &str, provider: Provider) -> String {
    scope(upstream.cdn.root(), &digest::sha256(catalog)).entry(&asset(relative, provider, None))
}

#[tokio::test]
async fn cache_survives_failed_runs_reuses_verified_bytes_and_repairs_corruption() {
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.path().into();
    upstream.enable_assets(false).cache_directory = Some(cache.path().into());
    let bytes = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b", CRI_PROVIDER),
        ],
        false,
    );
    upstream.put_catalog(bytes.clone());
    upstream.cdn.put("a", "first");
    let client = upstream.client();
    // The second resource fails; the completed first download remains a cache entry.
    assert!(matches!(client.fetch().await, Err(Error::Status(404))));
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    upstream.cdn.put("b", "second");
    let path = client.fetch().await.unwrap();
    let receipt: Receipt =
        sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt.update.unwrap().cache_hits, 1);
    assert_eq!(upstream.downloads("a"), 1);
    let id = entry(&upstream, &bytes, "a", Provider::Cri);
    std::fs::write(cache.path().join(id).join("data"), b"wrong").unwrap();
    let repaired = client.fetch().await.unwrap();
    assert_eq!(std::fs::read(repaired.join("assets/a")).unwrap(), b"first");
    assert_eq!(upstream.downloads("a"), 2);
    // Only integrity-checked complete directories exist; no pending file is published.
    assert!(!std::fs::read_dir(cache.path()).unwrap().any(|p| p
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".pending-")));
}

#[tokio::test]
async fn encrypted_cache_preserves_ciphertext_and_can_be_redecrypted_on_rerun() {
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.path().into();
    upstream.enable_assets(true).cache_directory = Some(cache.path().into());
    let raw = fixtures::BUNDLE_PREFIX;
    let bytes = catalog_fixture(
        &[(
            "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    );
    upstream.put_catalog(bytes.clone());
    upstream.cdn.put("fixture.bundle", raw);
    let client = upstream.client();
    let first = client.fetch().await.unwrap();
    let second = client.fetch().await.unwrap();
    assert_eq!(
        std::fs::read(first.join("assets/fixture.bundle")).unwrap(),
        std::fs::read(second.join("assets/fixture.bundle")).unwrap()
    );
    assert_eq!(upstream.downloads("fixture.bundle"), 1);
    let id = entry(
        &upstream,
        &bytes,
        "fixture.bundle",
        Provider::EncryptedBundle,
    );
    assert_eq!(
        std::fs::read(cache.path().join(id).join("data")).unwrap(),
        raw
    );
}

/// The names of the entries are a stored format: with other names an upgrade downloads everything again.
#[test]
fn cache_identity_of_earlier_versions_is_kept() {
    let scope = scope("https://static.example", &"a".repeat(64));
    for (provider, id) in [
        (
            Provider::Cri,
            "b21692bcfe54f1323b37305d6e373e64af4b9c15f38911a01038459e2461c9fa",
        ),
        (
            Provider::UnityBundle,
            "add8e11ee98ff8766bd02bd686751e6e159f80de22f588d7e653eb4023f79d33",
        ),
        (
            Provider::EncryptedBundle,
            "9df713469ab356dbc0ee2776d2e34d418f3bd949cc4f51dc95853cac18632a3e",
        ),
    ] {
        let name = scope.entry(&asset("sound/voice.acb", provider, None));
        assert_eq!(name, id);
    }
}

#[tokio::test]
async fn entries_of_earlier_versions_are_used_and_new_ones_have_the_same_files() {
    const METADATA: &str = r#"{"bytes":5,"sha256":"a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e"}"#;
    let output = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = output.path().into();
    upstream.enable_assets(false).cache_directory = Some(cache.path().into());
    let catalog = catalog_fixture(&[("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER)], false);
    upstream.put_catalog(catalog.clone());
    let entry = cache
        .path()
        .join(entry(&upstream, &catalog, "a", Provider::Cri));
    std::fs::create_dir(&entry).unwrap();
    std::fs::write(entry.join("metadata.json"), METADATA).unwrap();
    std::fs::write(entry.join("data"), "first").unwrap();
    // The CDN does not have the file, so only the entry can provide it.
    let client = upstream.client();
    let path = client.fetch().await.unwrap();
    assert_eq!(std::fs::read(path.join("assets/a")).unwrap(), b"first");
    assert_eq!(upstream.downloads("a"), 0);
    std::fs::remove_dir_all(&entry).unwrap();
    upstream.cdn.put("a", "first");
    client.fetch().await.unwrap();
    assert_eq!(upstream.downloads("a"), 1);
    let expected = [("data", "first"), ("metadata.json", METADATA)];
    let expected = expected.map(|(name, text)| (name.into(), text.into()));
    assert_eq!(files(&entry), expected.into());
}

#[test]
fn a_hit_that_cannot_be_recorded_is_only_a_warning() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = upstream::assets(None);
    config.cache_directory = Some(directory.path().into());
    let capture = Capture::start();
    // Without a limit nothing is recorded.
    let open = |config: &AssetConfig| Cache::open(config).unwrap().unwrap();
    open(&config).mark_used("absent");
    assert_eq!(capture.events(), []);
    config.cache_max_entries = Some(1);
    open(&config).mark_used("absent");
    let events = capture.events();
    let [event] = &events[..] else { panic!() };
    assert_eq!(event.level, tracing::Level::WARN);
    assert_eq!(event.fields["stage"], "cache_use_not_recorded");
    assert_eq!(event.fields["error_code"], "io_failed");
}

const HASH: [u8; 16] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

/// The names were calculated outside of this project from the values in the comments.
#[test]
fn names_that_follow_the_content_are_a_stored_format_too() {
    // content-1, jp, release, iOS, https://static.example, path, cri, hash, 0, 4660
    let voice = Content {
        hash: HASH,
        crc: 0,
        bytes: 4660,
    };
    let path = "sound/voice_00112233445566778899aabbccddeeff";
    assert_eq!(
        scope("https://static.example", "unused").entry(&asset(path, Provider::Cri, Some(voice))),
        "7df3f869d304c53a56dec86d86ccffb972d78c43ab0032c89fc5d7152c3ca523"
    );
    // content-1, hk, release, Android, https://static.example/prod/hk_1, path, encrypted, hash,
    // 4294967295, 4096
    let chat = Content {
        hash: HASH,
        crc: u32::MAX,
        bytes: 4096,
    };
    let path = "chat/a_00112233445566778899aabbccddeeff.bundle";
    let global = Scope {
        region: "hk",
        platform: "Android",
        ..scope("https://static.example/prod/hk_1", "unused")
    };
    assert_eq!(
        global.entry(&asset(path, Provider::EncryptedBundle, Some(chat))),
        "df90277ddd17149dc1b94513c06152885fa53f5325177e4af924c6ab012e6270"
    );
}

#[test]
fn cache_identity_isolated_by_origin_catalog_version_path_and_provider_and_lock_excludes_writers() {
    let name = |root: &str, directory: &str, hash: &str, path: &str, provider| {
        let scope = Scope {
            catalog_url: format!("{root}/asset/{directory}/catalog_main.bin"),
            ..scope(root, hash)
        };
        scope.entry(&asset(path, provider, None))
    };
    let id = name("https://one", "r1/iOS/h1", "hash1", "a", Provider::Cri);
    for (root, directory, hash, path, provider) in [
        ("https://two", "r1/iOS/h1", "hash1", "a", Provider::Cri),
        ("https://one", "r2/iOS/h1", "hash1", "a", Provider::Cri),
        ("https://one", "r1/iOS/h1", "hash2", "a", Provider::Cri),
        ("https://one", "r1/iOS/h1", "hash1", "b", Provider::Cri),
        (
            "https://one",
            "r1/iOS/h1",
            "hash1",
            "a",
            Provider::EncryptedBundle,
        ),
    ] {
        assert_ne!(id, name(root, directory, hash, path, provider));
    }
    let cache = tempfile::tempdir().unwrap();
    let guard = Guard::acquire(cache.path()).unwrap();
    assert!(matches!(Guard::acquire(cache.path()), Err(Error::Busy)));
    drop(guard);
    assert!(Guard::acquire(cache.path()).is_ok());
}

#[test]
fn cache_identity_separates_regions_even_with_shared_cdn_and_catalog() {
    let content = Content {
        hash: HASH,
        crc: 1,
        bytes: 2,
    };
    // Iff the content is known, the name follows it instead of the catalog.
    for content in [None, Some(content)] {
        let asset = asset("a", Provider::Cri, content);
        let shared = |region, environment: &str, platform| Scope {
            region,
            environment: environment.into(),
            platform,
            cdn_root: "https://shared".into(),
            catalog_url: "https://shared/catalog".into(),
            catalog_sha256: "same".into(),
        };
        let scope = shared("en", "release", "Android");
        let id = scope.entry(&asset);
        for other in [
            shared("kr", "release", "Android"),
            shared("en", "review", "Android"),
            shared("en", "release", "iOS"),
        ] {
            assert_ne!(id, other.entry(&asset));
        }
        let next = Scope {
            catalog_url: "https://shared/next/catalog".into(),
            catalog_sha256: "other".into(),
            ..scope
        };
        assert_eq!(id == next.entry(&asset), content.is_some());
        let other_root = Scope {
            cdn_root: "https://other".into(),
            catalog_url: "https://other/catalog".into(),
            ..next
        };
        assert_ne!(id, other_root.entry(&asset));
    }
}

#[test]
fn every_value_that_describes_a_file_is_part_of_its_name() {
    let scope = scope("https://static.example", "unused");
    let content = Content {
        hash: HASH,
        crc: 1,
        bytes: 2,
    };
    let name = |path: &str, provider, content| scope.entry(&asset(path, provider, Some(content)));
    let mut hash = HASH;
    hash[15] = 0;
    let names = [
        name("a", Provider::Cri, content),
        name("b", Provider::Cri, content),
        name("a", Provider::UnityBundle, content),
        name("a", Provider::EncryptedBundle, content),
        name("a", Provider::Cri, Content { hash, ..content }),
        name("a", Provider::Cri, Content { crc: 2, ..content }),
        name(
            "a",
            Provider::Cri,
            Content {
                bytes: 1,
                ..content
            },
        ),
        scope.entry(&asset("a", Provider::Cri, None)),
    ];
    let different: std::collections::BTreeSet<_> = names.iter().collect();
    assert_eq!(different.len(), names.len());
    assert!(names.iter().all(|name| digest::is_sha256(name)));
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
