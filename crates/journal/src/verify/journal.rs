//! Checks every resource of `resources.jsonl` and the files it declares.
use super::{
    inventory,
    summary::Summary,
    tree::{exact_tree, file_hash, regular},
    Object, VerificationProgress,
};
use crate::{
    options::{ContainerMode, UnusedRules},
    outputs::kind,
    raw_bundles::{self, Filter},
    report::ResourceReport,
    summary::ExportSummary,
};
use sirius_asset_core::Error;
use sirius_asset_files::{
    digest::{is_sha256, Meter},
    path::is_export_path,
};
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
    /// Those of them that were not in the download.
    pub(super) missing_resources: Vec<String>,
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
    unused_rules: UnusedRules,
}

pub(super) async fn check(
    directory: &Path,
    path: &Path,
    summary: &Summary,
    max_failed: usize,
    inventory: &mut inventory::Writer,
    progress: Option<&watch::Sender<VerificationProgress>>,
) -> Result<Journal, Error> {
    let Summary {
        declared: summary,
        raw,
        image_rules,
        ..
    } = summary;
    regular(path, false).await?;
    let mut lines = BufReader::new(tokio::fs::File::open(path).await.map_err(|_| Error::Io)?);
    let mut meter = Meter::new(u64::MAX);
    let mut journal = Journal {
        unused_rules: UnusedRules::new(image_rules.clone()),
        ..Journal::default()
    };
    while let Some(line) = read_line(&mut lines).await? {
        if journal.names.len() >= summary.input_files {
            return Err(Error::Verification);
        }
        meter.update(&line).map_err(|_| Error::Verification)?;
        let mut resource: ResourceReport =
            sonic_rs::from_slice(&line).map_err(|_| Error::Verification)?;
        journal.identify(&resource, summary)?;
        if !resource.errors.is_empty() {
            journal.add_failed(&resource, max_failed)?;
            continue;
        }
        let name = resource.output_directory.clone();
        journal.directories.insert(name.clone());
        let paths = declared_paths(&resource, summary, raw.as_ref())?;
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
            journal.unused_rules.record(&item);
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
    let digested = meter.finish();
    journal.journal_bytes = digested.bytes;
    journal.journal_sha256 = digested.sha256;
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
            || !is_export_path(&resource.source)
            || !resource.describes_source()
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
        if resource.missing {
            self.missing_resources.push(resource.source.clone());
        }
        for item in &resource.outputs {
            self.failed_files = self
                .failed_files
                .checked_add(1)
                .ok_or(Error::Verification)?;
            self.failed_bytes = self
                .failed_bytes
                .checked_add(item.bytes)
                .ok_or(Error::Verification)?;
            self.unused_rules.record(item);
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
            && self.missing_resources.len() == summary.missing
            && self.files.checked_add(self.failed_files) == Some(summary.output_files)
            && self.bytes.checked_add(self.failed_bytes) == Some(summary.output_bytes)
            && self.objects == summary.unity_objects
            && self.selected == summary.selected_unity_objects
            && self.skipped == summary.skipped_unity_objects
            && self.hits == summary.cache_hits
            && self.kinds == summary.payloads
            && self.unused_rules.patterns() == summary.unused_image_rules
    }
}

/// The output paths of a successful resource, once each output fits the options of the summary.
fn declared_paths(
    resource: &ResourceReport,
    summary: &ExportSummary,
    raw: Option<&Filter>,
) -> Result<HashSet<String>, Error> {
    raw_bundles::check_resource(raw, resource)?;
    let mut paths = HashSet::new();
    for item in &resource.outputs {
        if (item.kind == kind::ACB_CONTAINER && summary.cri.acb != ContainerMode::Preserve)
            || (item.kind == kind::USM_CONTAINER && summary.cri.usm != ContainerMode::Preserve)
        {
            return Err(Error::Verification);
        }
        raw_bundles::check_output(raw, resource, item)?;
        if !is_export_path(&item.path)
            || !paths.insert(item.path.clone())
            || !is_sha256(&item.sha256)
        {
            return Err(Error::Verification);
        }
    }
    Ok(paths)
}
