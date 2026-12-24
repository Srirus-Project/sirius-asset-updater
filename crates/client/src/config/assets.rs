//! Which resources to download, how many at once and within which limits.
use serde::Deserialize;
use sirius_asset_catalog::Selection;
use sirius_asset_core::Error;
use sirius_asset_files::lru::Limits;
use std::path::PathBuf;

/// The highest value of `max_missing_files`. The files of a real catalog are missing one by one; when the CDN
/// refuses more, something else is wrong.
const MAX_MISSING_FILES: usize = 1000;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetConfig {
    #[serde(default)]
    pub selection: Selection,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub cache_directory: Option<PathBuf>,
    /// A run that succeeded removes the least recently used files until the cache directory has at most
    /// this size. The files of the run itself always stay. Omitted, nothing is ever removed.
    #[serde(default)]
    pub cache_max_bytes: Option<u64>,
    /// The same limit for the number of files.
    #[serde(default)]
    pub cache_max_entries: Option<usize>,
    #[serde(default = "default_max_file")]
    pub max_file_bytes: u64,
    #[serde(default = "default_max_total")]
    pub max_total_bytes: u64,
    /// How many files a run may leave out because the CDN does not have them. None by default: then the
    /// first refused file ends the run.
    #[serde(default)]
    pub max_missing_files: usize,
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
    pub(crate) fn cache_limits(&self) -> Limits {
        Limits {
            bytes: self.cache_max_bytes,
            entries: self.cache_max_entries,
        }
    }
    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.selection.validate()?;
        if self
            .cache_directory
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
            || !self.cache_limits().is_valid()
            || (self.cache_directory.is_none() && self.cache_limits().any())
        {
            return Err(Error::Config);
        }
        if !(1..=16).contains(&self.concurrency)
            || self.max_file_bytes < 8
            || self.max_file_bytes > 2 * 1024 * 1024 * 1024
            || self.max_total_bytes < self.max_file_bytes
            || self.max_total_bytes > 128 * 1024 * 1024 * 1024
            || self.max_missing_files > MAX_MISSING_FILES
        {
            return Err(Error::Config);
        }
        Ok(())
    }
}
