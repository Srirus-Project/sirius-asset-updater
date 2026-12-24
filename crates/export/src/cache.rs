//! Private, content-addressed decoded resource cache. Never a publication itself.
mod eviction;
mod identity;
mod scope;
mod store;

use super::err;
use eviction::Budget;
pub(crate) use identity::Identities;
use serde::Serialize;
use sirius_asset_core::{cancel, Error};
use sirius_asset_files::{digest::sha256, lock::Guard};
use sirius_asset_journal::report::ResourceReport;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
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
        cancel::check(&self.cancel)?;
        if let Some(report) = self.restore(id, output, index)? {
            return Ok(report);
        }
        let report = decode()?;
        if report.errors.is_empty() {
            cancel::check(&self.cancel)?;
            self.store(id, &output.join(&report.output_directory), &report)?;
        }
        Ok(report)
    }
}
fn fingerprint(value: &impl Serialize) -> Result<String, Error> {
    Ok(sha256(&sonic_rs::to_vec(value).map_err(err)?))
}

#[cfg(test)]
mod tests;
