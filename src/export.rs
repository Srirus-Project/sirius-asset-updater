//! Offline, per-resource export. A successful download is not an export receipt.
mod admission;
mod cache;
mod config;
mod cri;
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
pub use config::ExportConfig;
pub(crate) use sirius_asset_journal::report::{ObjectIdentity, OutputRecord, ResourceReport};
pub use sirius_asset_journal::summary::ExportSummary;

fn err(e: impl std::fmt::Display) -> Error {
    Error::Export(e.to_string())
}
