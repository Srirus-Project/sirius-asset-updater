//! JSON bodies and the status of each ledger error.
use crate::jobs::JobError;
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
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
