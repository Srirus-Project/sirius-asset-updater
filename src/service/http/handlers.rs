//! One handler per route: request in, ledger or preview call, response out.
use super::{
    super::{
        dry_run::{self, Unplanned},
        engine::Service,
        profiles::{self, Profile},
    },
    response::{error, failure, json},
};
use crate::{
    jobs::{JobError, Operation, Request},
    region::Region,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::{sync::atomic::Ordering, time::Duration};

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
pub(super) async fn list(State(service): State<Service>) -> Response {
    json(StatusCode::OK, &service.inner.store.lock().await.list())
}
pub(super) async fn detail(State(service): State<Service>, Path(id): Path<String>) -> Response {
    match service.inner.store.lock().await.get(&id) {
        Some(job) => json(StatusCode::OK, job),
        None => failure(JobError::NotFound),
    }
}
pub(super) async fn submit(
    State(service): State<Service>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !service.inner.accepting.load(Ordering::Acquire) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Ok(submission) = sonic_rs::from_slice::<Submission>(&body) else {
        return failure(JobError::Invalid);
    };
    let request = Request {
        region: submission.region,
        profile: submission.profile,
        operation: submission.operation,
    };
    let Some(profile) = profiles::select(&service.inner.config.profiles, &request).cloned() else {
        return failure(JobError::Invalid);
    };
    let mut keys = headers.get_all("idempotency-key").iter();
    if submission.dry_run {
        // A preview never reserves or replays a key; reject rather than silently ignore it.
        if keys.next().is_some() {
            return error(
                StatusCode::BAD_REQUEST,
                "Idempotency-Key is not accepted with dry_run",
            );
        }
        return preview(&service, profile, request).await;
    }
    let key = match keys.next() {
        Some(value) => match value.to_str() {
            Ok(key) if keys.next().is_none() => Some(key),
            _ => return failure(JobError::Invalid),
        },
        None => None,
    };
    let mut store = service.inner.store.lock().await;
    let result = match key {
        Some(key) => store.submit_idempotent(request, key),
        None => store.submit(request),
    };
    drop(store);
    match result {
        Ok(job) => {
            service.inner.wake.notify_one();
            json(StatusCode::ACCEPTED, &job)
        }
        Err(e) => failure(e),
    }
}
async fn preview(service: &Service, profile: Profile, request: Request) -> Response {
    let closing = service.inner.closing.subscribe();
    let deadline = Duration::from_secs(service.inner.config.timeout_seconds);
    match dry_run::plan(profile, request, deadline, closing).await {
        Ok(plan) if plan.ready => json(StatusCode::OK, &plan),
        Ok(plan) => json(StatusCode::UNPROCESSABLE_ENTITY, &plan),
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
pub(super) async fn cancel(State(service): State<Service>, Path(id): Path<String>) -> Response {
    if !service.inner.config.allow_cancel {
        return error(
            StatusCode::CONFLICT,
            "job cancellation is disabled by configuration",
        );
    }
    match service.inner.store.lock().await.cancel(&id) {
        Ok(job) => {
            service.inner.wake.notify_one();
            json(StatusCode::ACCEPTED, &job)
        }
        Err(e) => failure(e),
    }
}
pub(super) async fn retry(State(service): State<Service>, Path(id): Path<String>) -> Response {
    if !service.inner.accepting.load(Ordering::Acquire) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut store = service.inner.store.lock().await;
    if let Some(job) = store.get(&id) {
        if profiles::select(&service.inner.config.profiles, &job.request).is_none() {
            return failure(JobError::Invalid);
        }
    }
    match store.retry(&id) {
        Ok(job) => {
            service.inner.wake.notify_one();
            json(StatusCode::ACCEPTED, &job)
        }
        Err(e) => failure(e),
    }
}
pub(super) async fn completion_status(State(service): State<Service>) -> Response {
    let store = service.inner.store.lock().await;
    json(
        StatusCode::OK,
        &service.inner.completion.report(&store).await,
    )
}
