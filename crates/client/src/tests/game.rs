//! Several resource versions of one game whose catalogs describe their files, for tests of the cache.
use super::upstream::Upstream;
use crate::CatalogClient;
use sirius_asset_catalog::{verify, Receipt};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{
    bundle,
    catalog::{described_catalog, Content, CRI_PROVIDER, CRYPT_PROVIDER},
    snapshot::{GLOBAL_BUNDLES, GLOBAL_HASH},
};
use std::path::Path;
use tempfile::TempDir;

/// A file as the CDN has it, and what its catalog says about it.
#[derive(Clone)]
pub(super) struct File {
    pub(super) name: String,
    pub(super) provider: &'static str,
    pub(super) bytes: Vec<u8>,
    pub(super) content: Content,
}

pub(super) fn file(stem: &str, provider: &'static str, plain: &[u8]) -> File {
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
pub(super) struct Game {
    pub(super) upstream: Upstream,
    pub(super) output: TempDir,
    pub(super) cache: TempDir,
}
impl Game {
    pub(super) async fn start(region: Region) -> Self {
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
    pub(super) fn id(&self, name: &str) -> String {
        if self.upstream.config.region == Region::Jp {
            format!("{{Fwk.Resource.RemoteAssetDir}}/{name}")
        } else {
            format!("https://dummy.net/asset/Android/{name}")
        }
    }

    /// Publishes a resource version with exactly these files.
    pub(super) fn release(&self, version: &str, files: &[&File]) {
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
    pub(super) fn release_catalog(&self, version: &str, catalog: Vec<u8>) {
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
    pub(super) async fn run(
        &self,
        client: &CatalogClient,
    ) -> (Result<Receipt, Error>, Vec<String>) {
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

    pub(super) async fn requested(&self) -> Vec<String> {
        let (receipt, files) = self.run(&self.upstream.client()).await;
        let update = receipt.unwrap().update.unwrap();
        assert_eq!(update.cache_hits + files.len(), update.assets.len());
        files
    }

    pub(super) fn cached(&self) -> usize {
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
