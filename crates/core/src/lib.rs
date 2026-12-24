//! Concepts and rules shared by every crate: errors, regions, providers, hosts, cancellation, secrets,
//! patterns, log targets, the application identity and the form of stored fields. Does no file or network IO.
pub mod cancel;
mod error;
pub mod host;
pub mod identity;
pub mod log;
pub mod pattern;
pub mod provider;
pub mod region;
pub mod secret;
pub mod stored;

pub use error::Error;
