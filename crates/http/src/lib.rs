//! HTTP surface of the job service: listener, TLS, authentication, routes and access log. Owns the axum
//! dependency.
//!
//! A [`ServiceConfig`] is the document of the service. [`run_file`] serves it until the process is told to
//! stop. Behind the routes everything is up to the [`Engine`](sirius_asset_app::Engine) of the app crate.
pub mod access_log;
mod auth;
mod config;
mod handlers;
mod listener;
mod response;
mod router;
mod serve;
mod service;
mod tls;

#[cfg(test)]
mod tests;

pub use config::ServiceConfig;
pub use serve::run_file;
pub use tls::TlsConfig;
