//! Offline, per-resource export. A successful download is not an export receipt.
mod cache;
mod config;
mod engines;
mod image;
mod media;
mod recorder;
mod resource;
mod run;
#[cfg(test)]
pub(crate) mod tests;
mod unity;
mod worker;

use crate::Error;
pub use config::{ExportConfig, MediaRetry};

fn err(e: impl std::fmt::Display) -> Error {
    Error::Export(e.to_string())
}
