//! What a job is: request, state, progress and result, as clients and `jobs.json` see them.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sirius_asset_catalog::{verify::Verification, Versions};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_files::path::is_release_name;

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("job state is already owned by another service")]
    Locked,
    #[error("invalid job request or service limits")]
    Invalid,
    #[error("job queue is full")]
    Full,
    #[error("job not found")]
    NotFound,
    #[error("job transition conflicts with its current state")]
    Conflict,
    #[error("job state could not be read or persisted")]
    Storage,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}
impl Status {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
    pub(crate) fn occupies_slot(self) -> bool {
        matches!(self, Self::Running | Self::Cancelling)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Update,
    Export,
    Verify,
}
/// Requests select configured profiles; callers cannot supply filesystem paths or credentials.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub region: Region,
    pub profile: String,
    pub operation: Operation,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Progress {
    pub phase: String,
    pub completed: u64,
    pub failed: u64,
    pub total: Option<u64>,
    pub bytes: u64,
}
/// Present only after the complete configured pipeline succeeds.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Outcome {
    pub verification: Verification,
    pub export: Option<ExportOutcome>,
    pub publication_id: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExportOutcome {
    pub full_export: bool,
    pub retained: bool,
    pub files: usize,
    pub bytes: u64,
    /// Resources left out of a partial publication (their previous files stay published).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed: usize,
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Job {
    pub id: String,
    pub request: Request,
    pub status: Status,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub progress: Progress,
    /// What the job works on, from the moment it is known. It stays when the job fails or is cancelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Versions>,
    /// Stable sanitized error code, never a raw upstream response or secret-bearing log.
    pub failure: Option<String>,
    /// What an upstream server answered with, if that is why the job failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub retry_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// Digest only: the raw caller key is never stored or returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_sha256: Option<String>,
}
/// Why a job failed, in the words of its record.
#[derive(Clone, Copy, Debug)]
pub struct Failure {
    pub(crate) code: &'static str,
    pub(crate) http_status: Option<u16>,
}
impl Failure {
    /// For a reason that no step of the job reports as an error.
    pub fn new(code: &'static str) -> Self {
        Self {
            code,
            http_status: None,
        }
    }
    /// Lowercase words, so that a record cannot hold a message by accident.
    pub(crate) fn valid(&self) -> bool {
        (1..=64).contains(&self.code.len())
            && self
                .code
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'_')
    }
}
impl From<&Error> for Failure {
    fn from(error: &Error) -> Self {
        Self {
            code: error.code(),
            http_status: error.http_status(),
        }
    }
}
/// The names a snapshot may have, so that a record cannot hold a text of any length.
pub(crate) fn valid_target(target: &Versions) -> bool {
    [
        &target.resource_version,
        &target.client_version,
        &target.protocol_version,
    ]
    .into_iter()
    .all(|version| is_release_name(version))
}
pub(crate) fn valid_request(request: &Request) -> bool {
    request.region != Region::Cn
        && !request.profile.is_empty()
        && request.profile.len() <= 64
        && request
            .profile
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
