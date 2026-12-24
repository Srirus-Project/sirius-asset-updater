//! Limits that all running jobs of the service keep together, on top of those in the documents of
//! each job.
use crate::config::EngineConfig;
use sirius_asset_admission::{budget::Budget, gate::Gate};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub(crate) struct Gates {
    pub(crate) media: Arc<Gate>,
    pub(crate) max_media_processes: usize,
    pub(crate) cpu: Arc<Gate>,
    pub(crate) max_cpu_stages: Option<usize>,
    pub(crate) uploads: Arc<Semaphore>,
    pub(crate) downloads: Arc<Semaphore>,
    /// Absent when the service does not limit the bytes in flight.
    pub(crate) bundle_bytes: Option<Arc<Budget>>,
}
impl Gates {
    pub(crate) fn new(config: &EngineConfig) -> Self {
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
