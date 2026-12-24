//! Downloads with catalogs that describe the content of their files, as those of the game do. The
//! cache follows that content from one resource version to the next.
use super::upstream::Upstream;
use crate::CatalogClient;
use sirius_asset_catalog::{verify, Receipt};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{
    bundle,
    catalog::{
        describe, described_catalog, encode, Content, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER,
    },
    snapshot::{GLOBAL_BUNDLES, GLOBAL_HASH},
};
use std::path::Path;
use tempfile::TempDir;

/// A file as the CDN has it, and what its catalog says about it.
#[derive(Clone)]
struct File {
    name: String,
    provider: &'static str,
    bytes: Vec<u8>,
    content: Content,
}

fn file(stem: &str, provider: &'static str, plain: &[u8]) -> File {
    let content = Content::of(plain);
    let extension = if provider == CRI_PROVIDER {
        ""
    } else {
        ".bundle"
    };
    let name = content.name(stem, extension);
    let bytes = match provider {
        CRYPT_PROVIDER => bundle::encrypt(name.rsplit('/').next().unwrap(), plain),
        _ => plain.to_vec(),
    };
    File {
        name,
        provider,
        bytes,
        content,
    }
}

/// Servers, an output and a cache for several runs.
struct Game {
    upstream: Upstream,
    output: TempDir,
    cache: TempDir,
}
impl Game {
    async fn start(region: Region) -> Self {
        let (output, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut upstream = Upstream::start(region).await;
        upstream.config.output = output.path().into();
        upstream.enable_assets(true).cache_directory = Some(cache.path().into());
        let retry = &mut upstream.config.network.asset_retry;
        (retry.delay_ms, retry.max_delay_ms) = (1, 1);
        Self {
            upstream,
            output,
            cache,
        }
    }

    /// The internal id of a file in a catalog of the region.
    fn id(&self, name: &str) -> String {
        if self.upstream.config.region == Region::Jp {
            format!("{{Fwk.Resource.RemoteAssetDir}}/{name}")
        } else {
            format!("https://dummy.net/asset/Android/{name}")
        }
    }

    /// Publishes a resource version with exactly these files.
    fn release(&self, version: &str, files: &[&File]) {
        let ids: Vec<_> = files.iter().map(|file| self.id(&file.name)).collect();
        let entries: Vec<_> = ids
            .iter()
            .zip(files)
            .map(|(id, file)| (id.as_str(), file.provider, file.content))
            .collect();
        self.release_catalog(version, described_catalog(&entries));
        for file in files {
            self.upstream.cdn.put(&file.name, file.bytes.clone());
        }
    }

    /// JP has a new directory for every version, Global one directory and a new catalog name.
    fn release_catalog(&self, version: &str, catalog: Vec<u8>) {
        let cdn = &self.upstream.cdn;
        if self.upstream.config.region == Region::Jp {
            let hash = format!("h-{version}");
            cdn.move_to(&format!("/asset/{version}/iOS/{hash}"));
            cdn.put("catalog_main.bin", catalog);
            self.upstream.api.update(|snapshot| {
                snapshot.resource_version = version.into();
                snapshot.platform_hash = hash;
            });
        } else {
            let name = format!("catalog_{version}.bin");
            let url = format!("{}{GLOBAL_BUNDLES}/{name}", cdn.root());
            cdn.put(&name, catalog);
            cdn.put(&format!("catalog_{version}.hash"), GLOBAL_HASH);
            self.upstream.api.update(|snapshot| {
                snapshot.resource_version = version.into();
                snapshot.catalog_url = Some(url);
            });
        }
    }

    /// Runs a client and returns its receipt with the files it requested, without the catalog.
    async fn run(&self, client: &CatalogClient) -> (Result<Receipt, Error>, Vec<String>) {
        let before = self.upstream.cdn.requested().len();
        let result = client.fetch().await;
        let requested = self.upstream.cdn.requested().split_off(before);
        let files = requested.into_iter();
        let files = files.filter(|name| !name.starts_with("catalog_")).collect();
        let receipt = match result {
            Ok(path) => {
                verify::verify(&path).await.unwrap();
                Ok(receipt(&path))
            }
            Err(error) => Err(error),
        };
        (receipt, files)
    }

    async fn requested(&self) -> Vec<String> {
        let (receipt, files) = self.run(&self.upstream.client()).await;
        let update = receipt.unwrap().update.unwrap();
        assert_eq!(update.cache_hits + files.len(), update.assets.len());
        files
    }

    fn cached(&self) -> usize {
        let entries = std::fs::read_dir(self.cache.path()).unwrap();
        entries
            .filter(|entry| entry.as_ref().unwrap().path().is_dir())
            .count()
    }
}

fn receipt(directory: &Path) -> Receipt {
    let bytes = std::fs::read(directory.join("receipt.json")).unwrap();
    sonic_rs::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn a_new_resource_version_requests_only_the_files_that_changed() {
    for region in [Region::Jp, Region::Hk] {
        let game = Game::start(region).await;
        let chat = file("chat/a", CRYPT_PROVIDER, b"UnityFS\0chat");
        let plain = file("plain", UNITY_PROVIDER, b"UnityFS\0plain");
        let voice = file("sound/voice", CRI_PROVIDER, b"@UTFvoice");
        game.release("1.0.0.1", &[&chat, &plain, &voice]);
        assert_eq!(game.requested().await.len(), 3);

        let changed = file("chat/a", CRYPT_PROVIDER, b"UnityFS\0chat, corrected");
        let added = file("sound/added", CRI_PROVIDER, b"@UTFadded");
        game.release("1.0.0.2", &[&changed, &plain, &voice, &added]);
        let expected = [&changed, &added].map(|file| file.name.clone());
        assert_eq!(game.requested().await, expected);

        // Nothing changed but the version, and the version before is still known.
        game.release("1.0.0.3", &[&changed, &plain, &voice, &added]);
        assert!(game.requested().await.is_empty());
        game.release("1.0.0.4", &[&chat, &plain, &voice]);
        assert!(game.requested().await.is_empty());
        assert_eq!(game.cached(), 5);
        assert_eq!(std::fs::read_dir(game.output.path()).unwrap().count(), 4);
    }
}

#[tokio::test]
async fn catalogs_of_other_languages_share_their_files() {
    let mut game = Game::start(Region::Kr).await;
    let shared = file("shared", UNITY_PROVIDER, b"UnityFS\0shared");
    let local = file("local", UNITY_PROVIDER, b"UnityFS\0korean");
    game.release("1.0.0.1", &[&shared]);
    assert_eq!(game.requested().await, [shared.name.as_str()]);
    let ids = [&shared, &local].map(|file| (game.id(&file.name), file.content));
    let entries = ids
        .each_ref()
        .map(|(id, content)| (id.as_str(), UNITY_PROVIDER, *content));
    let cdn = &game.upstream.cdn;
    cdn.put("catalog_1.0.0.1_ko.bin", described_catalog(&entries));
    cdn.put("catalog_1.0.0.1_ko.hash", GLOBAL_HASH);
    cdn.put(&local.name, local.bytes.clone());
    game.upstream.config.catalog_locale = Some("ko".into());
    assert_eq!(game.requested().await, [local.name]);
}

#[tokio::test]
async fn every_changed_value_of_a_row_requests_the_file_once() {
    let game = Game::start(Region::Jp).await;
    let first = file("voice", CRI_PROVIDER, b"@UTFvoice");
    game.release("1", &[&first]);
    assert_eq!(game.requested().await.len(), 1);
    // The same name with another checksum or length, which only a rebuilt file has.
    let mut checksum = first.clone();
    checksum.content.crc ^= 1;
    let mut length = first.clone();
    length.bytes.push(0);
    length.content.bytes += 1;
    let other = file("voice", CRI_PROVIDER, b"@UTFother");
    for (version, changed) in ["2", "3", "4"].iter().zip([checksum, length, other]) {
        game.release(version, &[&changed]);
        assert_eq!(game.requested().await, [changed.name], "{version}");
        assert!(game.requested().await.is_empty(), "{version}");
    }
}

#[tokio::test]
async fn rows_that_do_not_identify_their_file_keep_the_entries_of_one_version() {
    let voice = file("voice", CRI_PROVIDER, b"@UTFvoice");
    let mut empty = voice.content;
    empty.bytes = 0;
    let mut foreign = voice.content;
    foreign.hash[0] ^= 1;
    let mut conflict = voice.content;
    conflict.crc ^= 1;
    for (case, contents) in [
        vec![None],
        vec![Some(empty)],
        vec![Some(foreign)],
        vec![Some(voice.content), Some(conflict)],
        vec![Some(voice.content), None],
    ]
    .iter()
    .enumerate()
    {
        let game = Game::start(Region::Jp).await;
        game.upstream.cdn.put(&voice.name, voice.bytes.clone());
        let id = game.id(&voice.name);
        let entries = vec![(id.as_str(), CRI_PROVIDER); contents.len()];
        let (mut catalog, rows) = encode(&entries, false);
        let described: Vec<_> = rows
            .iter()
            .zip(contents)
            .filter_map(|(row, content)| Some((row, (*content)?)))
            .collect();
        describe(&mut catalog, &described);
        for version in ["1", "2"] {
            game.release_catalog(version, catalog.clone());
            assert_eq!(game.requested().await, [voice.name.as_str()], "case {case}");
            // Within a version the entry is used as before.
            assert!(game.requested().await.is_empty(), "case {case}");
        }
        assert_eq!(game.cached(), 2, "case {case}");
    }
}

#[tokio::test]
async fn a_cached_file_that_the_key_does_not_open_is_downloaded_once_and_replaced() {
    let mut game = Game::start(Region::Jp).await;
    let chat = file("chat", CRYPT_PROVIDER, b"UnityFS\0chat");
    let mut old_key = chat.clone();
    old_key.bytes.iter_mut().for_each(|byte| *byte ^= 0x55);
    // Without a key the client keeps what the CDN has, here encrypted with another key.
    let decrypt = game.upstream.config.assets.as_mut().unwrap().decrypt.take();
    game.release("1", &[&old_key]);
    assert_eq!(game.requested().await.len(), 1);

    game.upstream.config.assets.as_mut().unwrap().decrypt = decrypt;
    // While the CDN has nothing better, the run fails and the entry stays.
    let (result, files) = game.run(&game.upstream.client()).await;
    assert!(matches!(result, Err(Error::Bundle)));
    assert_eq!(files.len(), 1);
    game.release("2", &[&chat]);
    let (result, files) = game.run(&game.upstream.client()).await;
    let update = result.unwrap().update.unwrap();
    assert_eq!((update.cache_hits, files.len()), (0, 1));
    assert!(update.assets[0].decrypted);
    assert!(game.requested().await.is_empty());
    assert_eq!(game.cached(), 1);
}

#[tokio::test]
async fn a_file_with_another_length_is_requested_again_and_never_cached() {
    let game = Game::start(Region::Jp).await;
    let plain = file("plain", UNITY_PROVIDER, b"UnityFS\0plain");
    game.release("1", &[&plain]);
    let attempts = game.upstream.config.network.asset_retry.attempts;
    for wrong in [
        &b"UnityFS\0pla"[..],
        b"UnityFS\0plain and more",
        b"",
        b"<html>",
    ] {
        game.upstream.cdn.put(&plain.name, wrong.to_vec());
        let (result, files) = game.run(&game.upstream.client()).await;
        assert!(matches!(result, Err(Error::Transport)));
        assert_eq!(files.len(), attempts);
        assert_eq!(game.cached(), 0);
    }
    // The second attempt gets the file.
    let (cdn, name, bytes) = (game.upstream.cdn.clone(), plain.name, plain.bytes);
    let repaired = (cdn.clone(), name.clone());
    cdn.on_request(&name, move || repaired.0.put(&repaired.1, bytes));
    let (result, files) = game.run(&game.upstream.client()).await;
    assert_eq!(files, [name.clone(), name]);
    assert_eq!(result.unwrap().update.unwrap().total_bytes, 13);
    assert_eq!(game.cached(), 1);
}

#[tokio::test]
async fn a_cached_file_that_is_not_the_described_one_is_replaced() {
    let game = Game::start(Region::Jp).await;
    let plain = file("plain", UNITY_PROVIDER, b"UnityFS\0plain");
    game.release("1", &[&plain]);
    assert_eq!(game.requested().await.len(), 1);
    let entries = std::fs::read_dir(game.cache.path()).unwrap();
    let mut entries = entries.map(|entry| entry.unwrap().path());
    let entry = entries.find(|path| path.is_dir()).unwrap();
    // Consistent in itself, so only the catalog and the format of the file can refuse it.
    for damaged in [&b"UnityFS\0long file"[..], b"<html></html>"] {
        std::fs::write(entry.join("data"), damaged).unwrap();
        let digest = sirius_asset_files::digest::sha256(damaged);
        let metadata = format!(r#"{{"bytes":{},"sha256":"{digest}"}}"#, damaged.len());
        std::fs::write(entry.join("metadata.json"), metadata).unwrap();
        assert_eq!(game.requested().await, [plain.name.as_str()]);
        assert!(game.requested().await.is_empty());
        assert_eq!(std::fs::read(entry.join("data")).unwrap(), plain.bytes);
    }
}
