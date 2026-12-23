//! What the engine is told to do and within which limits, whatever document that came from.
use super::{completion, profiles::Profile};
use crate::Error;
use std::{collections::BTreeMap, path::PathBuf};

pub(super) struct EngineConfig {
    /// Whether clients may cancel jobs. Shutdown and the deadline always can.
    pub(super) allow_cancel: bool,
    pub(super) completion_notifications: Vec<completion::Config>,
    pub(super) state_directory: PathBuf,
    pub(super) output_directory: PathBuf,
    pub(super) max_concurrent_jobs: usize,
    pub(super) max_media_processes: usize,
    pub(super) max_cpu_stages: Option<usize>,
    pub(super) max_uploads: usize,
    pub(super) max_downloads: usize,
    pub(super) max_in_flight_bundle_bytes: u64,
    pub(super) max_queued_jobs: usize,
    pub(super) retain_terminal_jobs: usize,
    pub(super) timeout_seconds: u64,
    pub(super) profiles: BTreeMap<String, Profile>,
}
impl EngineConfig {
    /// The limits. Profiles and completion receivers need files and secrets and come later.
    pub(super) fn validate(&self) -> Result<(), Error> {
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
