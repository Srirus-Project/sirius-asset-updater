//! Concepts and rules shared by every crate: errors, regions, providers, cancellation, secrets, patterns,
//! log targets and the application identity. Does no file or network IO.
pub mod cancel;
mod error;
pub mod identity;
pub mod log;
pub mod pattern;
pub mod provider;
pub mod region;
pub mod secret;

pub use error::Error;
