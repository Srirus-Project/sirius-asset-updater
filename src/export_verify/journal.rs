//! Checks every resource of `resources.jsonl` and the files it declares.
use super::{
    inventory,
    tree::{exact_tree, file_hash, regular},
    valid_digest, Object, VerificationProgress,
};
use crate::{
    export::{ExportSummary, ResourceReport},
    export_options::ContainerMode,
    raw_bundles::Mode,
    Error,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    sync::watch,
};

pub(super) const MAX_REPORT: u64 = 16 * 1024 * 1024;

/// What the journal declares, summed over its lines.
#[derive(Default)]
pub(super) struct Journal {
    /// Directories of the successful resources.
    pub(super) directories: HashSet<String>,
    /// Sources of the failed resources, in journal order.
    pub(super) failed_resources: Vec<String>,
    /// Verified files of the successful resources.
    pub(super) files: usize,
    pub(super) bytes: u64,
    pub(super) journal_bytes: u64,
    pub(super) journal_sha256: String,
    names: HashSet<String>,
    sources: HashSet<String>,
    // Outputs a failed resource declared before failing: counted in the summary, never published.
    failed_files: usize,
    failed_bytes: u64,
    objects: usize,
    selected: usize,
    skipped: usize,
    hits: usize,
    kinds: BTreeMap<String, usize>,
}

pub(super) async fn check(
    directory: &Path,
    path: &Path,
    summary: &ExportSummary,
    max_failed: usize,
    inventory: &mut inventory::Writer,
    progress: Option<&watch::Sender<VerificationProgress>>,
) -> Result<Journal, Error> {
    regular(path, false).await?;
    let mut lines = BufReader::new(tokio::fs::File::open(path).await.map_err(|_| Error::Io)?);
    let mut hasher = Sha256::new();
    let mut journal = Journal::default();
    while let Some(line) = read_line(&mut lines).await? {
        if journal.names.len() >= summary.input_files {
            return Err(Error::Verification);
        }
        hasher.update(&line);
        journal.journal_bytes = journal
            .journal_bytes
            .checked_add(line.len() as u64)
            .ok_or(Error::Verification)?;
        let mut resource: ResourceReport =
            sonic_rs::from_slice(&line).map_err(|_| Error::Verification)?;
        journal.identify(&resource, summary)?;
        if !resource.errors.is_empty() {
            journal.add_failed(&resource, max_failed)?;
            continue;
        }
        let name = resource.output_directory.clone();
        journal.directories.insert(name.clone());
        let paths = declared_paths(&resource, summary)?;
        exact_tree(&directory.join(&name), &paths).await?;
        for item in std::mem::take(&mut resource.outputs) {
            let path = format!("{name}/{}", item.path);
            if file_hash(&directory.join(&path), item.bytes).await? != item.sha256 {
                return Err(Error::Verification);
            }
            journal.files = journal.files.checked_add(1).ok_or(Error::Verification)?;
            journal.bytes = journal
                .bytes
                .checked_add(item.bytes)
                .ok_or(Error::Verification)?;
            if journal.files > summary.output_files || journal.bytes > summary.output_bytes {
                return Err(Error::Verification);
            }
            if journal.files.is_multiple_of(256) {
                journal.report(progress);
            }
            *journal.kinds.entry(item.kind).or_default() += 1;
            inventory
                .append(&Object {
                    path,
                    bytes: item.bytes,
                    sha256: item.sha256,
                })
                .await?;
        }
        journal.add_objects(&resource)?;
        journal.hits += usize::from(resource.cache_hit);
        journal.report(progress);
    }
    if !journal.matches(summary) {
        return Err(Error::Verification);
    }
    journal.journal_sha256 = hex::encode(hasher.finalize());
    Ok(journal)
}

/// The next complete line within the size limit; `None` at the end of the file.
async fn read_line(lines: &mut BufReader<tokio::fs::File>) -> Result<Option<Vec<u8>>, Error> {
    let mut line = Vec::new();
    let size = lines
        .take(MAX_REPORT + 1)
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| Error::Io)?;
    if size == 0 {
        return Ok(None);
    }
    if size as u64 > MAX_REPORT || line.last() != Some(&b'\n') {
        return Err(Error::Verification);
    }
    Ok(Some(line))
}

impl Journal {
    /// Every resource has its own numbered directory and its own source.
    fn identify(
        &mut self,
        resource: &ResourceReport,
        summary: &ExportSummary,
    ) -> Result<(), Error> {
        let name = &resource.output_directory;
        let index = name.parse::<usize>().map_err(|_| Error::Verification)?;
        if name != &format!("{index:05}")
            || index >= summary.input_files
            || !self.names.insert(name.clone())
            || !self.sources.insert(resource.source.clone())
            || !safe_path(&resource.source)
            || !valid_digest(&resource.source_sha256)
        {
            return Err(Error::Verification);
        }
        Ok(())
    }
    fn add_failed(&mut self, resource: &ResourceReport, max_failed: usize) -> Result<(), Error> {
        if self.failed_resources.len() >= max_failed || resource.cache_hit {
            return Err(Error::Verification);
        }
        self.failed_resources.push(resource.source.clone());
        for item in &resource.outputs {
            self.failed_files = self
                .failed_files
                .checked_add(1)
                .ok_or(Error::Verification)?;
            self.failed_bytes = self
                .failed_bytes
                .checked_add(item.bytes)
                .ok_or(Error::Verification)?;
            *self.kinds.entry(item.kind.clone()).or_default() += 1;
        }
        self.add_objects(resource)
    }
    fn add_objects(&mut self, resource: &ResourceReport) -> Result<(), Error> {
        for (total, count) in [
            (&mut self.objects, resource.objects),
            (&mut self.selected, resource.selected_objects),
            (&mut self.skipped, resource.skipped_objects),
        ] {
            *total = total.checked_add(count).ok_or(Error::Verification)?;
        }
        Ok(())
    }
    fn report(&self, progress: Option<&watch::Sender<VerificationProgress>>) {
        if let Some(progress) = progress {
            progress.send_replace(VerificationProgress {
                files: self.files,
                bytes: self.bytes,
            });
        }
    }
    fn matches(&self, summary: &ExportSummary) -> bool {
        self.directories.len() == summary.succeeded
            && self.failed_resources.len() == summary.failed
            && self.files.checked_add(self.failed_files) == Some(summary.output_files)
            && self.bytes.checked_add(self.failed_bytes) == Some(summary.output_bytes)
            && self.objects == summary.unity_objects
            && self.selected == summary.selected_unity_objects
            && self.skipped == summary.skipped_unity_objects
            && self.hits == summary.cache_hits
            && self.kinds == summary.payloads
    }
}

/// The output paths of a successful resource, once each output fits the options of the summary.
fn declared_paths(
    resource: &ResourceReport,
    summary: &ExportSummary,
) -> Result<HashSet<String>, Error> {
    let raw_only = summary
        .raw_bundles
        .as_ref()
        .is_some_and(|r| r.mode == Mode::Only);
    if raw_only
        && (resource.outputs.len() != 1
            || resource.objects != 0
            || resource.selected_objects != 0
            || resource.skipped_objects != 0)
    {
        return Err(Error::Verification);
    }
    let mut paths = HashSet::new();
    for item in &resource.outputs {
        if (item.kind == "cri_acb_container" && summary.cri.acb != ContainerMode::Preserve)
            || (item.kind == "cri_usm_container" && summary.cri.usm != ContainerMode::Preserve)
        {
            return Err(Error::Verification);
        }
        if item.kind == "raw_bundle" {
            let raw = summary.raw_bundles.as_ref().ok_or(Error::Verification)?;
            if !raw.matches_path(&resource.source)
                || item.path != raw.output_path(&resource.source)?
                || item.sha256 != resource.source_sha256
                || item.object.is_some()
            {
                return Err(Error::Verification);
            }
        } else if raw_only {
            return Err(Error::Verification);
        }
        if !safe_path(&item.path) || !paths.insert(item.path.clone()) || !valid_digest(&item.sha256)
        {
            return Err(Error::Verification);
        }
    }
    Ok(paths)
}

fn safe_path(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 4096
        && !s.contains(['\\', ':', '\0'])
        && !s.chars().any(char::is_control)
        && s.split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}
