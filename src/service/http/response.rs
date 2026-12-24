//! JSON bodies and the status of each refusal.
use crate::service::engine::Refusal;
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sirius_asset_jobs::{Job, JobError};
use std::collections::BTreeMap;

pub(super) fn json(status: StatusCode, value: &impl Serialize) -> Response {
    match sonic_rs::to_string(value) {
        Ok(body) => (status, [(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
pub(super) fn error(status: StatusCode, message: &str) -> Response {
    json(status, &BTreeMap::from([("error", message)]))
}
pub(super) fn failure(e: JobError) -> Response {
    let status = match e {
        JobError::Invalid => StatusCode::BAD_REQUEST,
        JobError::Full => StatusCode::TOO_MANY_REQUESTS,
        JobError::NotFound => StatusCode::NOT_FOUND,
        JobError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    error(status, &e.to_string())
}
pub(super) fn refused(refusal: Refusal) -> Response {
    match refusal {
        Refusal::Closed => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Refusal::CancelDisabled => error(
            StatusCode::CONFLICT,
            "job cancellation is disabled by configuration",
        ),
        Refusal::Job(e) => failure(e),
    }
}
/// The job as it is after an accepted change, or why nothing changed.
pub(super) fn changed(result: Result<Job, Refusal>) -> Response {
    match result {
        Ok(job) => json(StatusCode::ACCEPTED, &job),
        Err(refusal) => refused(refusal),
    }
}
