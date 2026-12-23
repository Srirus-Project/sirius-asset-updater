//! Routes, body limit and access log.
use super::{
    super::engine::Service,
    auth::authorize,
    handlers::{cancel, completion_status, detail, list, retry, submit},
};
use axum::{
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
    Router,
};

impl Service {
    pub fn router(&self) -> Router {
        let protected = Router::new()
            .route("/api/v1/completion-notifications", get(completion_status))
            .route("/api/v1/jobs", get(list).post(submit))
            .route("/api/v1/jobs/{id}", get(detail))
            .route("/api/v1/jobs/{id}/cancel", post(cancel))
            .route("/api/v1/jobs/{id}/retry", post(retry))
            .route_layer(middleware::from_fn_with_state(self.clone(), authorize));
        let router = Router::new()
            .route("/health", get(|| async { "ok" }))
            .merge(protected)
            .layer(DefaultBodyLimit::max(8192))
            .with_state(self.clone());
        match &self.inner.access_log {
            Some(log) => log.wrap(router),
            None => router,
        }
    }
}
