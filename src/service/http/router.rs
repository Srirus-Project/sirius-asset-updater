//! Routes and the body limit.
use super::{
    auth::{authorize, Access},
    handlers::{cancel, completion_status, detail, list, retry, submit},
};
use crate::service::engine::Engine;
use axum::{
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
    Router,
};
use std::sync::Arc;

pub(super) fn routes(engine: Engine, access: Arc<Access>) -> Router {
    let protected = Router::new()
        .route("/api/v1/completion-notifications", get(completion_status))
        .route("/api/v1/jobs", get(list).post(submit))
        .route("/api/v1/jobs/{id}", get(detail))
        .route("/api/v1/jobs/{id}/cancel", post(cancel))
        .route("/api/v1/jobs/{id}/retry", post(retry))
        .route_layer(middleware::from_fn_with_state(access, authorize));
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .merge(protected)
        .layer(DefaultBodyLimit::max(8192))
        .with_state(engine)
}
