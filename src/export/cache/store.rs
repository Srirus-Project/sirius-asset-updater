//! Entry files: verified reuse and atomic storage of decoded outputs.
use super::{digest, fingerprint, Cache};
use crate::{
    export::{err, ResourceReport},
    Error,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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
        if !regular(&source, true) || !regular(&source.join("entry.json"), false) {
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
        self.check_cancel()?;
        let mut report = entry.report;
        report.output_directory = format!("{index:05}");
        report.cache_hit = true;
        fs::rename(work.path(), output.join(&report.output_directory)).map_err(err)?;
        let accessed = SystemTime::now();
        fs::OpenOptions::new()
            .write(true)
            .open(source.join("entry.json"))
            .map_err(err)?
            .set_modified(accessed)
            .map_err(err)?;
        if let Some(entry) = budget.entries.get_mut(id) {
            entry.1 = accessed;
        }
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
        if self.max_bytes.is_some_and(|limit| size > limit) {
            return Ok(());
        }
        let mut budget = self.budget.lock().map_err(|_| Error::Verification)?;
        self.make_room(&mut budget, Some(id), size, 1)?;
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
        self.check_cancel()?;
        let target = self.root.join(id);
        if let Ok(meta) = fs::symlink_metadata(&target) {
            if meta.is_dir() {
                fs::remove_dir_all(&target).map_err(err)?;
            } else {
                fs::remove_file(&target).map_err(err)?;
            }
        }
        fs::rename(work.path(), target).map_err(err)?;
        if let Some(old) = budget.entries.insert(id.into(), (size, SystemTime::now())) {
            budget.bytes -= old.0;
        }
        budget.bytes = budget.bytes.checked_add(size).ok_or(Error::Size)?;
        Ok(())
    }
    fn copy_outputs(
        &self,
        source: &Path,
        destination: &Path,
        report: &ResourceReport,
    ) -> Result<bool, Error> {
        if !regular(source, true) {
            return Ok(false);
        }
        let mut total = 0u64;
        let mut paths = std::collections::BTreeSet::new();
        for item in &report.outputs {
            self.check_cancel()?;
            if !safe_path(&item.path) || !paths.insert(&item.path) || !digest(&item.sha256) {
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
                if !regular(&path, i + 1 != components.len()) {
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
            let mut hash = Sha256::new();
            let mut size = 0u64;
            let mut buffer = [0u8; 65536];
            loop {
                self.check_cancel()?;
                let n = file.read(&mut buffer).map_err(err)?;
                if n == 0 {
                    break;
                }
                size = size.checked_add(n as u64).ok_or(Error::Size)?;
                if size > item.bytes {
                    return Ok(false);
                }
                hash.update(&buffer[..n]);
                out.write_all(&buffer[..n]).map_err(err)?;
            }
            if size != item.bytes || hex::encode(hash.finalize()) != item.sha256 {
                return Ok(false);
            }
            out.sync_all().map_err(err)?;
        }
        Ok(true)
    }
}
fn regular(path: &Path, directory: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| if directory { m.is_dir() } else { m.is_file() })
}
fn safe_path(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}
