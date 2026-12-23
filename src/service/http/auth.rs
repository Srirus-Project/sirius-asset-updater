//! One bearer token for every job route, and an optional user agent filter behind it.
use super::super::engine::Service;
use axum::{
    extract::State,
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

pub(super) async fn authorize(
    State(service): State<Service>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let expected = format!("Bearer {}", service.inner.token);
    if request
        .headers()
        .get_all(header::AUTHORIZATION)
        .iter()
        .count()
        != 1
        || request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            != Some(expected.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(prefix) = &service.inner.config.user_agent_prefix {
        let values = request.headers().get_all(header::USER_AGENT);
        if values.iter().count() != 1
            || !values
                .iter()
                .next()
                .and_then(|h| h.to_str().ok())
                .is_some_and(|v| v.starts_with(prefix))
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    next.run(request).await
}
