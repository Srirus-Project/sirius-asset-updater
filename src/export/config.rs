//! Export configuration document, its validation and the service gates attached to it.
mod media_retry;

pub use media_retry::MediaRetry;

use crate::Error;
use serde::Deserialize;
use sirius_asset_admission::{budget::Budget, cpu_policy, gate::Gate, stages};
use sirius_asset_journal::{
    options::{
        media_backend::Backend, read_kinds, AudioFormats, CriExport, ImageFormats, Selection,
        VideoExport,
    },
    raw_bundles,
};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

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
    #[serde(skip, default = "cpu_policy::available_cpus")]
    pub(super) detected_cpus: usize,
    #[serde(skip)]
    pub(super) cpu_gate: Gate,
    #[serde(skip)]
    pub(super) service_cpu_gate: Option<(Arc<Gate>, usize)>,
    #[serde(default)]
    pub stage_limits: stages::Config,
    #[serde(skip)]
    pub(super) stage_gates: stages::Gates,
    #[serde(default)]
    pub max_in_flight_bundle_bytes: u64,
    #[serde(skip)]
    pub(super) local_resource_budget: OnceLock<Budget>,
    #[serde(skip)]
    pub(super) service_resource_budget: Option<Arc<Budget>>,
    #[serde(default = "default_media_concurrency")]
    pub media_concurrency: usize,
    #[serde(skip)]
    pub(super) media_gate: Arc<Gate>,
    #[serde(skip)]
    pub(super) service_media_gate: Option<(Arc<Gate>, usize)>,
    #[serde(default = "media_timeout")]
    pub media_timeout_seconds: u64,
    #[serde(default)]
    pub media_retry: MediaRetry,
    #[serde(skip)]
    pub(super) media_counters: super::media::Counters,
    #[serde(skip)]
    pub(super) cancel: Arc<std::sync::atomic::AtomicBool>,
    #[serde(default)]
    pub ffmpeg: PathBuf,
    #[serde(default = "max_output")]
    pub max_resource_output_bytes: u64,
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
pub(super) fn max_output() -> u64 {
    2 * 1024 * 1024 * 1024
}

impl ExportConfig {
    /// Whether the CRI key a decoding export reads at start is present and parseable.
    /// Offline: reads only this process's environment and never returns the value.
    /// Mirrors what a job reads: the CRI key for decoded media, and the split-ACB XOR secret
    /// whenever it is configured and either media is decoded or the export cache is enabled
    /// (the cache scope fingerprint always includes it).
    pub(crate) fn secrets_ready(&self) -> bool {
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
    pub(super) fn raw_only(&self) -> bool {
        self.raw_bundles
            .as_ref()
            .is_some_and(raw_bundles::Config::only)
    }
    pub fn validate(&self) -> Result<(), Error> {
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
        super::media::Strategy::from(self.media_backend).validate()?;
        self.media_retry.validate()?;
        self.image.validate()?;
        if let Some(raw) = &self.raw_bundles {
            raw.validate()?;
        }
        if self.cache_directory.is_some() && !self.retain_outputs
            || self
                .cache_directory
                .as_ref()
                .is_some_and(|p| p.as_os_str().is_empty())
            || self.cache_max_bytes == Some(0)
            || self
                .cache_max_entries
                .is_some_and(|n| n == 0 || n > 1_000_000)
            || (self.cache_directory.is_none()
                && (self.cache_max_bytes.is_some() || self.cache_max_entries.is_some()))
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
        Ok(())
    }
    pub(crate) fn set_service_cpu_gate(&mut self, gate: Arc<Gate>, limit: Option<usize>) {
        self.service_cpu_gate = limit.map(|limit| (gate, limit));
    }
    pub(crate) fn set_service_resource_budget(&mut self, budget: Option<Arc<Budget>>) {
        self.service_resource_budget = budget;
    }
    pub(crate) fn set_service_media_gate(&mut self, gate: Arc<Gate>, limit: usize) {
        self.service_media_gate = Some((gate, limit));
    }
}

#[cfg(test)]
mod tests;
