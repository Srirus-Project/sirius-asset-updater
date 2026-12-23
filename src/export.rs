//! Offline, per-resource export. A successful download is not an export receipt.
mod admission;
mod cache;
mod config;
mod cri;
mod engines;
mod image;
mod media;
mod recorder;
mod report;
mod resource;
mod run;
mod summary;
#[cfg(test)]
pub(crate) mod tests;
mod unity;
mod worker;

use crate::Error;
pub use config::ExportConfig;
pub(crate) use report::{ObjectIdentity, OutputRecord, ResourceReport};
pub use summary::ExportSummary;

fn err(e: impl std::fmt::Display) -> Error {
    Error::Export(e.to_string())
}
