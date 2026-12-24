//! HTTP surface of the job service: listener, TLS, authentication, routes and access log. Owns the axum
//! dependency.
pub mod access_log;
mod listener;
mod tls;

#[cfg(test)]
mod tests;

pub use listener::serve;
pub use tls::{InvalidTls, LoadedTls, TlsConfig};
