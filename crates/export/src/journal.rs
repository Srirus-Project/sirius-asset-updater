//! `resources.jsonl` and `summary.json` of a run. Both tell about every finished resource at any time, so
//! that a job can report its progress and an interrupted run shows what it had done.
use crate::{
    err,
    progress::{Progress, Watcher},
    recorder::write_json,
};
use sirius_asset_core::{log, Error};
use sirius_asset_journal::{
    directory,
    options::{ImageRules, UnusedRules},
    report::ResourceReport,
    summary::ExportSummary,
};
use sirius_asset_media::Counters;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub(crate) struct Journal {
    root: PathBuf,
    resources: fs::File,
    summary: ExportSummary,
    unused_rules: UnusedRules,
    watcher: Watcher,
}
impl Journal {
    /// Starts both files with the first resource. `summary` describes the run and counts nothing yet. The
    /// watcher gets the counters now and with every resource.
    pub(crate) fn create(
        root: &Path,
        summary: ExportSummary,
        image_rules: ImageRules,
        watcher: Watcher,
    ) -> Result<Self, Error> {
        let journal = Self {
            root: root.into(),
            resources: fs::File::create(root.join(directory::RESOURCES)).map_err(err)?,
            summary,
            unused_rules: UnusedRules::new(image_rules),
            watcher,
        };
        journal.report();
        Ok(journal)
    }
    fn report(&self) {
        if let Some(watcher) = &self.watcher {
            watcher.send_replace(Progress::from(&self.summary));
        }
    }
    /// Appends one resource and replaces the summary. `media` has the counts of the run so far.
    pub(crate) fn add(&mut self, report: &ResourceReport, media: &Counters) -> Result<(), Error> {
        let summary = &mut self.summary;
        if report.errors.is_empty() {
            summary.succeeded += 1;
            summary.cache_hits += usize::from(report.cache_hit);
        } else {
            summary.failed += 1;
            summary.missing += usize::from(report.missing);
        }
        summary.unity_objects += report.objects;
        summary.selected_unity_objects += report.selected_objects;
        summary.skipped_unity_objects += report.skipped_objects;
        for output in &report.outputs {
            summary.output_files += 1;
            summary.output_bytes += output.bytes;
            *summary.payloads.entry(output.kind.clone()).or_default() += 1;
            self.unused_rules.record(output);
        }
        summary.unused_image_rules = self.unused_rules.patterns();
        self.resources
            .write_all(&sonic_rs::to_vec(report).map_err(err)?)
            .map_err(err)?;
        self.resources.write_all(b"\n").map_err(err)?;
        self.resources.flush().map_err(err)?;
        let completed = summary.succeeded + summary.failed;
        if completed.is_multiple_of(25) || !report.errors.is_empty() {
            tracing::info!(
                target: log::EXPORT,
                stage = "export",
                completed,
                total = summary.input_files,
                failed = summary.failed,
                bytes = summary.output_bytes,
                "Resource export progress"
            );
        }
        summary.ffi_conversions = media.ffi_conversions.load(Ordering::Relaxed);
        summary.media_fallbacks = media.fallbacks.load(Ordering::Relaxed);
        summary.media_retries = media.retries.load(Ordering::Relaxed);
        self.write_summary()?;
        self.report();
        Ok(())
    }
    /// Says whether every resource was exported, after the last one was added.
    pub(crate) fn finish(mut self) -> Result<ExportSummary, Error> {
        let summary = &mut self.summary;
        summary.complete = summary.failed == 0
            && summary.succeeded == summary.input_files
            && summary.output_files > 0;
        self.write_summary()?;
        Ok(self.summary)
    }
    fn write_summary(&self) -> Result<(), Error> {
        write_json(&self.root.join(directory::SUMMARY), &self.summary)
    }
}

#[cfg(test)]
mod tests;
