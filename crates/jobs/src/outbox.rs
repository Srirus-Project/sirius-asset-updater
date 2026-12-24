//! Completion notices of successful jobs, kept in the ledger until every recipient accepted them.
use crate::model::{valid_request, Job, JobError, Outcome, Request, Status};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sirius_asset_core::region::Region;
use sirius_asset_files::digest::is_sha256;
use std::collections::HashSet;

/// Completion notices contain the persisted result, never source paths or credentials.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Completion {
    pub schema_version: u8,
    pub job_id: String,
    pub request: Request,
    pub outcome: Outcome,
    pub completed_at: DateTime<Utc>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CompletionDelivery {
    pub event: Completion,
    pub pending_targets: Vec<String>,
}
#[derive(Clone)]
pub struct CompletionTarget {
    pub region: Region,
    /// Stable hash of recipient identity; endpoint/credential material is not persisted here.
    pub identity: String,
}
pub(crate) const MAX_COMPLETION_EVENTS: usize = 4096;
const MAX_COMPLETION_TARGETS: usize = 16;

fn bounded_completion(event: &Completion) -> bool {
    sonic_rs::to_vec(event).is_ok_and(|bytes| bytes.len() <= 65536)
}
pub(crate) fn check_deliveries(deliveries: &[CompletionDelivery]) -> Result<(), JobError> {
    if deliveries.len() > MAX_COMPLETION_EVENTS {
        return Err(JobError::Storage);
    }
    let mut events = HashSet::new();
    for delivery in deliveries {
        let event = &delivery.event;
        let mut targets = HashSet::new();
        if !bounded_completion(event)
            || event.schema_version != 1
            || uuid::Uuid::parse_str(&event.job_id).is_err()
            || !events.insert(&event.job_id)
            || !valid_request(&event.request)
            || event.outcome.verification.region != event.request.region
            || delivery.pending_targets.is_empty()
            || delivery.pending_targets.len() > MAX_COMPLETION_TARGETS
            || delivery
                .pending_targets
                .iter()
                .any(|id| !is_sha256(id) || !targets.insert(id))
        {
            return Err(JobError::Storage);
        }
    }
    Ok(())
}
/// Jobs that may still complete and then need room for their notice.
fn reserved(jobs: &[Job], targets: &[CompletionTarget]) -> usize {
    jobs.iter()
        .filter(|j| !j.status.terminal() && targets.iter().any(|t| t.region == j.request.region))
        .count()
}
/// Adds a notice for every job completed in `jobs` but not yet in `previous`.
pub(crate) fn append_completed(
    deliveries: &mut Vec<CompletionDelivery>,
    previous: &[Job],
    jobs: &[Job],
    targets: &[CompletionTarget],
) -> Result<(), JobError> {
    for job in jobs {
        if job.status != Status::Completed
            || previous
                .iter()
                .any(|old| old.id == job.id && old.status == Status::Completed)
        {
            continue;
        }
        if let Some(outcome) = &job.outcome {
            let pending_targets: Vec<_> = targets
                .iter()
                .filter(|t| t.region == job.request.region)
                .map(|t| t.identity.clone())
                .collect();
            if !pending_targets.is_empty() {
                if deliveries.len() >= MAX_COMPLETION_EVENTS {
                    return Err(JobError::Full);
                }
                let delivery = CompletionDelivery {
                    event: Completion {
                        schema_version: 1,
                        job_id: job.id.clone(),
                        request: job.request.clone(),
                        outcome: outcome.clone(),
                        completed_at: job.updated_at,
                    },
                    pending_targets,
                };
                if !bounded_completion(&delivery.event) {
                    return Err(JobError::Invalid);
                }
                deliveries.push(delivery);
            }
        }
    }
    Ok(())
}
/// Recipients must differ, and every unfinished job of theirs still needs room for its notice.
pub(crate) fn check_targets(
    targets: &[CompletionTarget],
    deliveries: &[CompletionDelivery],
    jobs: &[Job],
) -> Result<(), JobError> {
    let mut identities = HashSet::new();
    if targets.len() > MAX_COMPLETION_TARGETS
        || targets.iter().any(|t| {
            t.region == Region::Cn || !is_sha256(&t.identity) || !identities.insert(&t.identity)
        })
    {
        return Err(JobError::Invalid);
    }
    if reserved(jobs, targets) + deliveries.len() > MAX_COMPLETION_EVENTS {
        return Err(JobError::Full);
    }
    Ok(())
}
/// Whether a new job of `region` could still have its notice recorded.
pub(crate) fn has_room(
    region: Region,
    targets: &[CompletionTarget],
    deliveries: &[CompletionDelivery],
    jobs: &[Job],
) -> bool {
    !targets.iter().any(|t| t.region == region)
        || deliveries.len() + reserved(jobs, targets) < MAX_COMPLETION_EVENTS
}
/// Drops `target` from the notice of `job_id`, and the notice once nobody is left to tell.
pub(crate) fn acknowledge(
    deliveries: &mut Vec<CompletionDelivery>,
    job_id: &str,
    target: &str,
) -> Result<(), JobError> {
    if !is_sha256(target) || uuid::Uuid::parse_str(job_id).is_err() {
        return Err(JobError::Invalid);
    }
    let delivery = deliveries
        .iter_mut()
        .find(|d| d.event.job_id == job_id)
        .ok_or(JobError::NotFound)?;
    if !delivery.pending_targets.iter().any(|id| id == target) {
        return Err(JobError::NotFound);
    }
    delivery.pending_targets.retain(|id| id != target);
    deliveries.retain(|d| !d.pending_targets.is_empty());
    Ok(())
}
