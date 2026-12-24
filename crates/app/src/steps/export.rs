//! Runs the exporter with the limits of the service and judges its summary.
use super::{follow::Early, Run};
use sirius_asset_core::{log, Error};
use sirius_asset_export::{ExportConfig, ExportRuntime};
use sirius_asset_jobs::Progress;
use sirius_asset_journal::summary::ExportSummary;
use std::path::{Path, PathBuf};
use tokio::sync::watch;

impl Run<'_> {
    /// Accepts a complete export, or one with up to `max_failed` failed resources.
    pub(super) async fn export(
        &self,
        mut config: ExportConfig,
        input: PathBuf,
        output: &Path,
        max_failed: usize,
    ) -> Result<ExportSummary, Error> {
        let gates = self.gates;
        let runtime = ExportRuntime {
            media_gate: Some((gates.media.clone(), gates.max_media_processes)),
            cpu_gate: gates.max_cpu_stages.map(|limit| (gates.cpu.clone(), limit)),
            budget: gates.bundle_bytes.clone(),
        };
        config.input = input;
        config.output = output.to_path_buf();
        let (progress_tx, progress_rx) = watch::channel(sirius_asset_export::Progress::default());
        let task = config.run_with_progress(runtime, self.stop.clone(), progress_tx);
        let record = || self.progress.record(progress(&progress_rx.borrow()));
        let summary = self.follow(task, Early::Await, record).await?;
        let partial = summary.failed > 0
            && summary.failed <= max_failed
            && summary.succeeded > 0
            && summary.succeeded.checked_add(summary.failed) == Some(summary.input_files)
            && summary.output_files > 0;
        if !(partial || (summary.complete && summary.failed == 0)) {
            return Err(Error::Verification);
        }
        if partial {
            tracing::warn!(
                target: log::SERVICE,
                failed = summary.failed,
                max_failed,
                "Export finished with failed resources; publishing the rest"
            );
        }
        Ok(summary)
    }
}
pub(super) fn progress(export: &sirius_asset_export::Progress) -> Progress {
    Progress {
        phase: "export".into(),
        completed: export.completed,
        failed: export.failed,
        total: export.total,
        bytes: export.bytes,
    }
}
