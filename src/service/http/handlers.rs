//! One handler per route: request in, engine call, response out.
use super::response::{changed, error, failure, json, refused};
use crate::{
    region::Region,
    service::{
        dry_run::Unplanned,
        engine::{Engine, Refusal},
    },
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use sirius_asset_jobs::{JobError, Operation, Request};

/// HTTP submission body. `dry_run` is transport-only and never reaches the persisted [`Request`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    region: Region,
    profile: String,
    operation: Operation,
    #[serde(default)]
    dry_run: bool,
}
pub(super) async fn list(State(engine): State<Engine>) -> Response {
    json(StatusCode::OK, &engine.list().await)
}
pub(super) async fn detail(State(engine): State<Engine>, Path(id): Path<String>) -> Response {
    match engine.status(&id).await {
        Some(job) => json(StatusCode::OK, &job),
        None => failure(JobError::NotFound),
    }
}
pub(super) async fn submit(
    State(engine): State<Engine>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // A stopping service does not judge what it will not take.
    if !engine.accepting() {
        return refused(Refusal::Closed);
    }
    let Ok(submission) = sonic_rs::from_slice::<Submission>(&body) else {
        return failure(JobError::Invalid);
    };
    let request = Request {
        region: submission.region,
        profile: submission.profile,
        operation: submission.operation,
    };
    // A wrong profile is reported before a wrong key.
    if !engine.supports(&request) {
        return failure(JobError::Invalid);
    }
    let mut keys = headers.get_all("idempotency-key").iter();
    if submission.dry_run {
        // A preview never reserves or replays a key; reject rather than silently ignore it.
        if keys.next().is_some() {
            return error(
                StatusCode::BAD_REQUEST,
                "Idempotency-Key is not accepted with dry_run",
            );
        }
        return preview(&engine, request).await;
    }
    let key = match keys.next() {
        Some(value) => match value.to_str() {
            Ok(key) if keys.next().is_none() => Some(key),
            _ => return failure(JobError::Invalid),
        },
        None => None,
    };
    changed(engine.submit(request, key).await)
}
async fn preview(engine: &Engine, request: Request) -> Response {
    match engine.dry_run(request).await {
        Ok(plan) if plan.ready => json(StatusCode::OK, &plan),
        Ok(plan) => json(StatusCode::UNPROCESSABLE_ENTITY, &plan),
        Err(Unplanned::Unsupported) => failure(JobError::Invalid),
        Err(Unplanned::ShuttingDown) => {
            error(StatusCode::SERVICE_UNAVAILABLE, "service is shutting down")
        }
        Err(Unplanned::DeadlineExceeded) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "dry-run planning deadline exceeded",
        ),
        Err(Unplanned::Panicked) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
pub(super) async fn cancel(State(engine): State<Engine>, Path(id): Path<String>) -> Response {
    changed(engine.cancel(&id).await)
}
pub(super) async fn retry(State(engine): State<Engine>, Path(id): Path<String>) -> Response {
    changed(engine.retry(&id).await)
}
pub(super) async fn completion_status(State(engine): State<Engine>) -> Response {
    json(StatusCode::OK, &engine.completion_status().await)
}
