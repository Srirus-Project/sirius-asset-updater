//! One offline export: queueing, permits, engine calls, records and the decoded cache.
//!
//! An [`ExportConfig`] names a verified download and what to make of it. Running it writes one directory
//! per resource, `resources.jsonl` and `summary.json`; a successful download is not an export receipt. A
//! process with several exports gives each of them an [`ExportRuntime`] with the limits that they share.
mod cache;
mod config;
mod journal;
mod plan;
mod recorder;
mod resource;
mod run;
mod runtime;
#[cfg(test)]
mod tests;
mod worker;

pub use config::{ExportConfig, MediaRetry};
pub use runtime::ExportRuntime;
/// The offline check of what a run wrote.
pub use sirius_asset_journal::verify;

use runtime::Exporter;
use sirius_asset_core::Error;
use sirius_asset_files::FileError;

/// Keeps the text of a failed file operation, as [`err`] does.
fn file_err(error: FileError) -> Error {
    match error {
        FileError::Io(error) => err(error),
        error => error.into(),
    }
}
fn err(e: impl std::fmt::Display) -> Error {
    Error::Export(e.to_string())
}
