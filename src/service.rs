//! Authenticated, bounded job service around the Sirius pipeline.
mod cancel;
pub(crate) mod completion;
mod documents;
mod dry_run;
mod engine;
mod http;
mod profiles;
mod progress;
mod scheduler;
mod steps;

pub(crate) use cancel::cancelled;
pub use engine::Service;
pub use http::{run_file, ServiceConfig};
pub use profiles::Profile;

#[cfg(test)]
mod tests;
