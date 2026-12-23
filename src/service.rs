//! Authenticated, bounded job service around the Sirius pipeline. Everything outside `http` is the
//! engine, which works without a transport.
mod cancel;
pub(crate) mod completion;
mod config;
mod documents;
mod dry_run;
mod engine;
mod gates;
mod http;
mod profiles;
mod progress;
mod scheduler;
mod state;
mod steps;

pub(crate) use cancel::cancelled;
pub use http::{run_file, Service, ServiceConfig};
pub use profiles::Profile;

#[cfg(test)]
mod tests;
