//! The HTTP surface of the service. Only this module knows axum; it reaches jobs through
//! [`Engine`](super::engine::Engine) alone.
mod auth;
mod config;
mod handlers;
mod response;
mod router;
mod serve;
mod service;

pub use config::ServiceConfig;
pub use serve::run_file;
pub use service::Service;
