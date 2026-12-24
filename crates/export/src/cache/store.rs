//! Entry files: verified reuse and atomic storage of decoded outputs.
use super::{fingerprint, Cache};
use crate::{err, file_err};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{cancel, log, Error};
use sirius_asset_files::{
    copy::exact_blocking,
    digest::is_sha256,
    entry::{is_directory, is_file},
    lru,
    path::is_cached_output_path,
    FileError,
};
use sirius_asset_journal::report::ResourceReport;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::SystemTime,
};

const MAX_REPORT: u64 = 16 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    pub(super) schema: u8,
    pub(super) identity: String,
    pub(super) report_sha256: String,
    pub(super) report: ResourceReport,
}
impl Cache {
    pub(super) fn restore(
        &self,
        id: &str,
        output: &Path,
        index: usize,
    ) -> Result<Option<ResourceReport>, Error> {
        // Cache copies share this lock with eviction; decoder work stays outside it.
        let mut budget = self.budget.lock().map_err(|_| Error::Verification)?;
        let source = self.root.join(id);
        if !is_directory(&source) || !is_file(&source.join("entry.json")) {
            return Ok(None);
        }
        let mut bytes = vec![];
        fs::File::open(source.join("entry.json"))
            .map_err(err)?
            .take(MAX_REPORT + 1)
            .read_to_end(&mut bytes)
            .map_err(err)?;
        if bytes.len() as u64 > MAX_REPORT {
            return Ok(None);
        }
        let Ok(entry) = sonic_rs::from_slice::<Entry>(&bytes) else {
            return Ok(None);
        };
        if entry.schema != 1
            || entry.identity != id
            || !entry.report.errors.is_empty()
            || entry.report_sha256 != fingerprint(&entry.report)?
        {
            return Ok(None);
        }
        let work = tempfile::Builder::new()
            .prefix(".reuse-")
            .tempdir_in(output)
            .map_err(err)?;
        if !self.copy_outputs(&source.join("data"), work.path(), &entry.report)? {
            return Ok(None);
        }
        cancel::check(&self.cancel)?;
        let mut report = entry.report;
        report.output_directory = format!("{index:05}");
        report.cache_hit = true;
        fs::rename(work.path(), output.join(&report.output_directory)).map_err(err)?;
        let accessed = SystemTime::now();
        record_use(&source.join("entry.json"), accessed);
        budget.used(id, accessed);
        Ok(Some(report))
    }
    pub(super) fn store(
        &self,
        id: &str,
        source: &Path,
        report: &ResourceReport,
    ) -> Result<(), Error> {
        let bytes = sonic_rs::to_vec(&Entry {
            schema: 1,
            identity: id.into(),
            report_sha256: fingerprint(report)?,
            report: report.clone(),
        })
        .map_err(err)?;
        if bytes.len() as u64 > MAX_REPORT {
            return Err(Error::Size);
        }
        let size = report
            .outputs
            .iter()
            .try_fold(bytes.len() as u64, |n, item| {
                n.checked_add(item.bytes).ok_or(Error::Size)
            })?;
        if self.limits.bytes.is_some_and(|limit| size > limit) {
            return Ok(());
        }
        let mut budget = self.budget.lock().map_err(|_| Error::Verification)?;
        self.make_room(&mut budget, Some((id, size)))?;
        let work = tempfile::Builder::new()
            .prefix(".pending-export-")
            .tempdir_in(&self.root)
            .map_err(err)?;
        let data = work.path().join("data");
        fs::create_dir(&data).map_err(err)?;
        if !self.copy_outputs(source, &data, report)? {
            return Err(Error::Verification);
        }
        let mut metadata = fs::File::create(work.path().join("entry.json")).map_err(err)?;
        metadata.write_all(&bytes).map_err(err)?;
        metadata.sync_all().map_err(err)?;
        // Windows refuses to rename a directory while any file inside it is open.
        drop(metadata);
        cancel::check(&self.cancel)?;
        let target = self.root.join(id);
        if fs::symlink_metadata(&target).is_ok() {
            lru::delete(&target).map_err(file_err)?;
        }
        fs::rename(work.path(), target).map_err(err)?;
        budget
            .insert(id.into(), size, SystemTime::now())
            .map_err(file_err)
    }
    fn copy_outputs(
        &self,
        source: &Path,
        destination: &Path,
        report: &ResourceReport,
    ) -> Result<bool, Error> {
        if !is_directory(source) {
            return Ok(false);
        }
        let mut total = 0u64;
        let mut paths = std::collections::BTreeSet::new();
        for item in &report.outputs {
            cancel::check(&self.cancel)?;
            if !is_cached_output_path(&item.path)
                || !paths.insert(&item.path)
                || !is_sha256(&item.sha256)
            {
                return Ok(false);
            }
            total = total.checked_add(item.bytes).ok_or(Error::Size)?;
            if total > self.limit {
                return Ok(false);
            }
            let mut path = source.to_owned();
            let components: Vec<_> = item.path.split('/').collect();
            for (i, part) in components.iter().enumerate() {
                path.push(part);
                let last = i + 1 == components.len();
                if !(if last {
                    is_file(&path)
                } else {
                    is_directory(&path)
                }) {
                    return Ok(false);
                }
            }
            let mut file = fs::File::open(&path).map_err(err)?;
            if file.metadata().map_err(err)?.len() != item.bytes {
                return Ok(false);
            }
            let target = destination.join(&item.path);
            fs::create_dir_all(target.parent().ok_or(Error::AssetPath)?).map_err(err)?;
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
                .map_err(err)?;
            match exact_blocking(&mut file, &mut out, item.bytes, &self.cancel) {
                Ok(copied) if copied.sha256 == item.sha256 => {}
                Ok(_) | Err(FileError::TooLong | FileError::Changed) => return Ok(false),
                Err(error) => return Err(file_err(error)),
            }
            out.sync_all().map_err(err)?;
        }
        Ok(true)
    }
}
/// For the order in which the limits remove entries. The outputs are complete without the record.
pub(super) fn record_use(marker: &Path, time: SystemTime) {
    if let Err(error) = lru::mark_used(marker, time) {
        tracing::warn!(
            target: log::EXPORT,
            stage = "cache_use_not_recorded",
            error_code = Error::from(error).code(),
            "Last use of a cached resource was not recorded; the limits may remove it too early"
        );
    }
}
