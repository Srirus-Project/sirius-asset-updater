//! Limits that all running jobs of the service keep together, on top of those in the documents of
//! each job.
use super::config::EngineConfig;
use sirius_asset_admission::{budget::Budget, gate::Gate};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub(super) struct Gates {
    pub(super) media: Arc<Gate>,
    pub(super) max_media_processes: usize,
    pub(super) cpu: Arc<Gate>,
    pub(super) max_cpu_stages: Option<usize>,
    pub(super) uploads: Arc<Semaphore>,
    pub(super) downloads: Arc<Semaphore>,
    /// Absent when the service does not limit the bytes in flight.
    pub(super) bundle_bytes: Option<Arc<Budget>>,
}
impl Gates {
    pub(super) fn new(config: &EngineConfig) -> Self {
        Self {
            media: Arc::default(),
            max_media_processes: config.max_media_processes,
            cpu: Arc::default(),
            max_cpu_stages: config.max_cpu_stages,
            uploads: Arc::new(Semaphore::new(config.max_uploads)),
            downloads: Arc::new(Semaphore::new(config.max_downloads)),
            bundle_bytes: (config.max_in_flight_bundle_bytes > 0)
                .then(|| Arc::new(Budget::new(config.max_in_flight_bundle_bytes))),
        }
    }
}
