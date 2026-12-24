//! Runs the exporter with the limits of the service and judges its summary.
use super::Run;
use crate::Error;
use sirius_asset_core::log;
use sirius_asset_export::{ExportConfig, ExportRuntime};
use sirius_asset_jobs::Progress;
use sirius_asset_journal::summary::ExportSummary;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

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
        let task = config.run_controlled(runtime, self.stop.clone());
        tokio::pin!(task);
        let summary = loop {
            tokio::select! {
                result = &mut task => break result?,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    if let Ok(bytes) = tokio::fs::read(output.join("summary.json")).await {
                        if let Ok(summary) = sonic_rs::from_slice::<ExportSummary>(&bytes) {
                            if self.progress.record(progress(&summary)).await.is_err() {
                                // Signal cancellation and await the exporter; dropping it would detach blocking workers.
                                let _ = self.cancel.send(true);
                                let _ = task.await;
                                return Err(Error::Io);
                            }
                        }
                    }
                }
            }
        };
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
pub(super) fn progress(summary: &ExportSummary) -> Progress {
    Progress {
        phase: "export".into(),
        completed: summary.succeeded as u64,
        failed: summary.failed as u64,
        total: Some(summary.input_files as u64),
        bytes: summary.output_bytes,
    }
}
