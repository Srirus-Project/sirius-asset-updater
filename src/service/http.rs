//! The HTTP surface of the service.
mod auth;
mod config;
mod handlers;
mod response;
mod router;
mod serve;

pub use config::ServiceConfig;
pub use serve::run_file;
