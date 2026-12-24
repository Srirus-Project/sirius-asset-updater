//! Names of the cache entries. They are a stored format: a changed rule downloads everything again.
use sha2::{Digest, Sha256};
use sirius_asset_catalog::{Asset, Content};
use sirius_asset_core::provider::Provider;

/// Starts the names that follow a content. A new rule for them needs another tag; the names that
/// follow a catalog start with a region and have none.
const CONTENT_TAG: &str = "content-1";

/// What all files of one download have in common. Regions, environments, platforms and CDN roots
/// never share an entry, even where names, hashes and sizes are equal.
pub(crate) struct Scope {
    pub(crate) region: &'static str,
    pub(crate) environment: String,
    pub(crate) platform: &'static str,
    /// The root the snapshot names. The bundle directory below it has the version in the JP layout.
    pub(crate) cdn_root: String,
    pub(crate) catalog_url: String,
    pub(crate) catalog_sha256: String,
}
impl Scope {
    /// A file whose content the catalog identifies keeps its entry in every later version. All other
    /// files belong to this one catalog.
    pub(crate) fn entry(&self, asset: &Asset) -> String {
        match &asset.content {
            Some(content) => self.by_content(&asset.relative_path, asset.provider, content),
            None => self.by_catalog(&asset.relative_path, asset.provider),
        }
    }
    fn by_content(&self, relative: &str, provider: Provider, content: &Content) -> String {
        digest([
            CONTENT_TAG,
            self.region,
            &self.environment,
            self.platform,
            &self.cdn_root,
            relative,
            provider_name(provider),
            &hex::encode(content.hash),
            &content.crc.to_string(),
            &content.bytes.to_string(),
        ])
    }
    /// The only rule until 1.2.9.
    fn by_catalog(&self, relative: &str, provider: Provider) -> String {
        let release = format!(
            "{}:{}:{}:{}",
            self.region, self.environment, self.platform, self.catalog_url
        );
        digest([
            &release,
            &self.catalog_sha256,
            relative,
            provider_name(provider),
        ])
    }
}
fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::EncryptedBundle => "encrypted",
        Provider::UnityBundle => "unity",
        Provider::Cri => "cri",
    }
}
/// None of the values contains the separator, so different values have different names.
fn digest<const N: usize>(values: [&str; N]) -> String {
    let mut hash = Sha256::new();
    for value in values {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    hex::encode(hash.finalize())
}
