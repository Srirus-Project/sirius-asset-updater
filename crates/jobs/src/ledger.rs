//! The contents of `jobs.json`: its schema, the checks on load and what a restart changes.
use crate::{
    model::{valid_request, valid_target, Job, JobError, Status},
    outbox::{check_deliveries, CompletionDelivery},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sirius_asset_files::digest::is_sha256;
use std::collections::HashSet;

/// The schema written. Schema 1, which has no completions, is still read.
pub(crate) const SCHEMA_VERSION: u8 = 2;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Ledger {
    pub(crate) schema_version: u8,
    pub(crate) jobs: Vec<Job>,
    #[serde(default)]
    pub(crate) completions: Vec<CompletionDelivery>,
}
impl Ledger {
    pub(crate) fn empty() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            jobs: vec![],
            completions: vec![],
        }
    }
    /// One record that the service could not have written refuses the whole ledger.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, JobError> {
        let ledger: Self = sonic_rs::from_slice(bytes).map_err(|_| JobError::Storage)?;
        if !matches!(ledger.schema_version, 1 | SCHEMA_VERSION) {
            return Err(JobError::Storage);
        }
        check_deliveries(&ledger.completions)?;
        check_jobs(&ledger.jobs)?;
        Ok(ledger)
    }
    /// Jobs that occupied a slot lost their worker with the previous process.
    pub(crate) fn fail_interrupted(&mut self) {
        for job in &mut self.jobs {
            if job.status.occupies_slot() {
                job.status = Status::Failed;
                job.outcome = None;
                job.failure = Some("service_interrupted".into());
                job.updated_at = Utc::now();
            }
        }
    }
}
fn check_jobs(jobs: &[Job]) -> Result<(), JobError> {
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    for job in jobs {
        if job
            .idempotency_sha256
            .as_ref()
            .is_some_and(|key| !is_sha256(key) || !keys.insert(key))
            || uuid::Uuid::parse_str(&job.id).is_err()
            || !ids.insert(&job.id)
            || !valid_request(&job.request)
            || job
                .target
                .as_ref()
                .is_some_and(|target| !valid_target(target))
        {
            return Err(JobError::Storage);
        }
    }
    Ok(())
}
