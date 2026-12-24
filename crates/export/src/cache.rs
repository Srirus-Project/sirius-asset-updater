//! Private, content-addressed decoded resource cache. Never a publication itself.
mod eviction;
mod identity;
mod scope;
mod store;

use super::err;
use eviction::Budget;
pub(crate) use identity::Identities;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sirius_asset_core::Error;
use sirius_asset_files::lock::Guard;
use sirius_asset_journal::report::ResourceReport;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

pub(super) struct Cache {
    root: PathBuf,
    scope: String,
    limit: u64,
    max_bytes: Option<u64>,
    max_entries: Option<usize>,
    budget: Mutex<Budget>,
    cancel: Arc<AtomicBool>,
    _guard: Guard,
}
impl Cache {
    pub(super) fn process(
        &self,
        id: &str,
        output: &Path,
        index: usize,
        decode: impl FnOnce() -> Result<ResourceReport, Error>,
    ) -> Result<ResourceReport, Error> {
        self.check_cancel()?;
        if let Some(report) = self.restore(id, output, index)? {
            return Ok(report);
        }
        let report = decode()?;
        if report.errors.is_empty() {
            self.check_cancel()?;
            self.store(id, &output.join(&report.output_directory), &report)?;
        }
        Ok(report)
    }
    fn check_cancel(&self) -> Result<(), Error> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}
fn fingerprint(value: &impl Serialize) -> Result<String, Error> {
    Ok(hex::encode(Sha256::digest(
        sonic_rs::to_vec(value).map_err(err)?,
    )))
}
fn digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests;
