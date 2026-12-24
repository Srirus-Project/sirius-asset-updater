//! Routes and the body limit.
use crate::{
    auth::{authorize, Access},
    handlers::{cancel, completion_status, detail, list, retry, submit},
};
use axum::{
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
    Router,
};
use sirius_asset_app::Engine;
use std::sync::Arc;

pub(crate) fn routes(engine: Engine, access: Arc<Access>) -> Router {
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
