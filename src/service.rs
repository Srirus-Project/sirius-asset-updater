//! Authenticated, bounded job service around the Sirius pipeline.
mod cancel;
pub(crate) mod completion;
mod config;
mod documents;
mod dry_run;
mod engine;
mod http;
mod profiles;
mod progress;
mod scheduler;
mod serve;
mod steps;

pub(crate) use cancel::cancelled;
pub use config::ServiceConfig;
pub use engine::Service;
pub use profiles::Profile;
pub use serve::run_file;

#[cfg(test)]
mod tests;
