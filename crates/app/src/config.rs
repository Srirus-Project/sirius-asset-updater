//! What the engine is told to do and within which limits, whatever document that came from.
use crate::{completion, profiles::Profile};
use sirius_asset_core::Error;
use std::{collections::BTreeMap, path::PathBuf};

/// Every setting of the engine. It has no defaults, because these belong to the document it came from.
pub struct EngineConfig {
    /// Whether clients may cancel jobs. Shutdown and the deadline always can.
    pub allow_cancel: bool,
    pub completion_notifications: Vec<completion::Config>,
    pub state_directory: PathBuf,
    pub output_directory: PathBuf,
    pub max_concurrent_jobs: usize,
    pub max_media_processes: usize,
    pub max_cpu_stages: Option<usize>,
    pub max_uploads: usize,
    pub max_downloads: usize,
    pub max_in_flight_bundle_bytes: u64,
    pub max_queued_jobs: usize,
    pub retain_terminal_jobs: usize,
    pub timeout_seconds: u64,
    pub profiles: BTreeMap<String, Profile>,
}
impl EngineConfig {
    /// The limits. Profiles and completion receivers need files and secrets and come later.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.profiles.is_empty()
            || self.max_concurrent_jobs == 0
            || self.max_concurrent_jobs > 64
            || self.max_cpu_stages.is_some_and(|n| !(1..=256).contains(&n))
            || !(1..=16).contains(&self.max_media_processes)
            || !(1..=32).contains(&self.max_uploads)
            || !(1..=64).contains(&self.max_downloads)
            || self.max_queued_jobs == 0
            || self.timeout_seconds == 0
        {
            return Err(Error::Config);
        }
        Ok(())
    }
}
