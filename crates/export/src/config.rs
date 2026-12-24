//! Export configuration document and its validation.
mod media_retry;

pub use media_retry::MediaRetry;

use serde::Deserialize;
use sirius_asset_admission::{cpu_policy, stages};
use sirius_asset_core::Error;
use sirius_asset_files::lru::Limits;
use sirius_asset_journal::{
    options::{
        live2d::Live2dExport, media_backend::Backend, read_kinds, AudioFormats, CriExport,
        ImageFormats, ImageRule, ImageRules, Selection, VideoExport,
    },
    raw_bundles::{self, Filter},
};
use sirius_asset_media::{Program, Strategy};
use std::{path::PathBuf, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportConfig {
    #[serde(default)]
    pub logging: Option<sirius_asset_logging::Config>,
    pub input: PathBuf,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub selection: Selection,
    #[serde(default)]
    pub read_kinds: read_kinds::Policy,
    #[serde(default)]
    pub cri: CriExport,
    #[serde(default)]
    pub raw_bundles: Option<raw_bundles::Config>,
    #[serde(default)]
    pub image: ImageFormats,
    #[serde(default)]
    pub image_rules: Vec<ImageRule>,
    #[serde(default)]
    pub live2d: Live2dExport,
    #[serde(default)]
    pub audio: AudioFormats,
    #[serde(default)]
    pub video: VideoExport,
    #[serde(default)]
    pub media_backend: Backend,
    pub output: PathBuf,
    #[serde(default)]
    pub retain_outputs: bool,
    #[serde(default)]
    pub cache_directory: Option<PathBuf>,
    #[serde(default)]
    pub cache_revision: String,
    #[serde(default)]
    pub cache_max_bytes: Option<u64>,
    #[serde(default)]
    pub cache_max_entries: Option<usize>,
    #[serde(default)]
    pub cri_key_env: String,
    #[serde(default)]
    pub split_acb_xor_env: Option<String>,
    #[serde(default = "default_workers")]
    pub concurrency: usize,
    #[serde(default)]
    pub cpu: cpu_policy::Config,
    #[serde(default)]
    pub stage_limits: stages::Config,
    #[serde(default)]
    pub max_in_flight_bundle_bytes: u64,
    #[serde(default = "default_media_concurrency")]
    pub media_concurrency: usize,
    #[serde(default = "media_timeout")]
    pub media_timeout_seconds: u64,
    #[serde(default)]
    pub media_retry: MediaRetry,
    #[serde(default)]
    pub ffmpeg: PathBuf,
    #[serde(default = "max_output")]
    pub max_resource_output_bytes: u64,
}

/// The patterns of a configuration, compiled once for a whole run.
pub(crate) struct Compiled {
    pub(crate) raw: Option<Filter>,
    pub(crate) image_rules: ImageRules,
}

fn default_media_concurrency() -> usize {
    2
}
fn media_timeout() -> u64 {
    120
}
fn default_workers() -> usize {
    4
}
pub(crate) fn max_output() -> u64 {
    2 * 1024 * 1024 * 1024
}

impl ExportConfig {
    /// Whether the CRI key a decoding export reads at start is present and parseable.
    /// Offline: reads only this process's environment and never returns the value.
    /// Mirrors what a job reads: the CRI key for decoded media, and the split-ACB XOR secret
    /// whenever it is configured and either media is decoded or the export cache is enabled
    /// (the cache scope fingerprint always includes it).
    pub fn secrets_ready(&self) -> bool {
        let cri = self.raw_only()
            || std::env::var(&self.cri_key_env).is_ok_and(|v| v.parse::<u64>().is_ok());
        let split = match &self.split_acb_xor_env {
            Some(name) if self.cache_directory.is_some() || !self.raw_only() => {
                std::env::var(name).is_ok()
            }
            _ => true,
        };
        cri && split
    }
    /// The names of the variables with secrets that an export can read.
    pub fn secret_env_names(&self) -> impl Iterator<Item = &str> {
        let key = Some(&*self.cri_key_env).filter(|name| !name.is_empty());
        key.into_iter().chain(self.split_acb_xor_env.as_deref())
    }
    pub(crate) fn raw_only(&self) -> bool {
        self.raw_bundles
            .as_ref()
            .is_some_and(raw_bundles::Config::only)
    }
    pub(crate) fn cache_limits(&self) -> Limits {
        Limits {
            bytes: self.cache_max_bytes,
            entries: self.cache_max_entries,
        }
    }
    pub fn validate(&self) -> Result<(), Error> {
        self.checked().map(drop)
    }
    /// Checks everything. The patterns are compiled for that and returned for the run.
    pub(crate) fn checked(&self) -> Result<Compiled, Error> {
        if let Some(log) = &self.logging {
            log.validate().map_err(|_| Error::Config)?;
        }
        if !self.raw_only() && (self.cri_key_env.is_empty() || self.ffmpeg.as_os_str().is_empty()) {
            return Err(Error::Config);
        }
        self.cpu.validate()?;
        self.stage_limits.validate()?;
        self.selection.validate()?;
        self.read_kinds.validate()?;
        self.live2d.validate(&self.selection, &self.read_kinds)?;
        self.strategy().validate()?;
        self.media_retry.validate()?;
        self.image.validate()?;
        let compiled = Compiled {
            raw: self.raw_bundles.as_ref().map(Filter::new).transpose()?,
            image_rules: ImageRules::new(&self.image_rules)?,
        };
        if self.cache_directory.is_some() && !self.retain_outputs
            || self
                .cache_directory
                .as_ref()
                .is_some_and(|p| p.as_os_str().is_empty())
            || !self.cache_limits().is_valid()
            || (self.cache_directory.is_none() && self.cache_limits().any())
            || self.cache_revision.len() > 256
            || (self.cache_directory.is_none() && !self.cache_revision.is_empty())
        {
            return Err(Error::Config);
        }
        if !(1..=3600).contains(&self.media_timeout_seconds)
            || !(1..=64).contains(&self.concurrency)
            || !(1..=4).contains(&self.media_concurrency)
            || self.max_resource_output_bytes == 0
            || self.max_resource_output_bytes > 16 * 1024 * 1024 * 1024
        {
            return Err(Error::Config);
        }
        Ok(compiled)
    }
    pub(crate) fn ffmpeg(&self) -> Program<'_> {
        Program {
            path: &self.ffmpeg,
            key_env: &self.cri_key_env,
        }
    }
    /// For one FFmpeg command with its retries, or for one conversion with its fallback.
    pub(crate) fn media_timeout(&self) -> Duration {
        Duration::from_secs(self.media_timeout_seconds)
    }
    pub(crate) fn strategy(&self) -> Strategy {
        match self.media_backend {
            Backend::Cli => Strategy::Cli,
            Backend::Ffi => Strategy::Ffi,
            Backend::Auto => Strategy::Auto,
        }
    }
}

#[cfg(test)]
mod tests;
