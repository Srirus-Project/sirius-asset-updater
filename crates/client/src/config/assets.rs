//! Which resources to download, how many at once and within which limits.
use serde::Deserialize;
use sirius_asset_catalog::Selection;
use sirius_asset_core::Error;
use std::path::PathBuf;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetConfig {
    #[serde(default)]
    pub selection: Selection,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub cache_directory: Option<PathBuf>,
    #[serde(default = "default_max_file")]
    pub max_file_bytes: u64,
    #[serde(default = "default_max_total")]
    pub max_total_bytes: u64,
    #[serde(default)]
    pub decrypt: Option<DecryptConfig>,
}
fn default_concurrency() -> usize {
    4
}
fn default_max_file() -> u64 {
    512 * 1024 * 1024
}
fn default_max_total() -> u64 {
    16 * 1024 * 1024 * 1024
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecryptConfig {
    pub key_hex_env: String,
    pub nonce_seed_hex_env: String,
}
impl AssetConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.selection.validate()?;
        if self
            .cache_directory
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(Error::Config);
        }
        if !(1..=16).contains(&self.concurrency)
            || self.max_file_bytes < 8
            || self.max_file_bytes > 2 * 1024 * 1024 * 1024
            || self.max_total_bytes < self.max_file_bytes
            || self.max_total_bytes > 128 * 1024 * 1024 * 1024
        {
            return Err(Error::Config);
        }
        Ok(())
    }
}
