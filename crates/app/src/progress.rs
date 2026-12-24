//! What a running job writes to the ledger about itself.
use sirius_asset_core::{log, Error};
use sirius_asset_jobs::{JobStore, Progress};
use tokio::sync::Mutex;

pub(crate) struct Reporter<'a> {
    store: &'a Mutex<JobStore>,
    job_id: &'a str,
}
impl<'a> Reporter<'a> {
    pub(crate) fn new(store: &'a Mutex<JobStore>, job_id: &'a str) -> Self {
        Self { store, job_id }
    }
    /// Announces the next step; its counters start at zero.
    pub(crate) async fn phase(&self, phase: &str) -> Result<(), Error> {
        tracing::info!(
            target: log::SERVICE,
            job_id = self.job_id,
            stage = phase,
            "Job stage"
        );
        self.record(Progress {
            phase: phase.into(),
            ..Progress::default()
        })
        .await
    }
    pub(crate) async fn record(&self, progress: Progress) -> Result<(), Error> {
        self.store
            .lock()
            .await
            .progress(self.job_id, progress)
            .map_err(|_| Error::Io)?;
        Ok(())
    }
}
