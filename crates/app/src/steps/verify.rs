//! Offline verification of the job's input and of the export made from it.
use super::Run;
use sirius_asset_catalog::verify::{verify_with_versions, Verification};
use sirius_asset_core::{cancel::cancelled, Error};
use sirius_asset_jobs::Progress;
use sirius_asset_journal::verify::{verify_with_progress, Report, VerificationProgress};
use std::{path::Path, time::Duration};
use tokio::sync::watch;

impl Run<'_> {
    pub(super) async fn verify_input(&self, input: &Path) -> Result<Verification, Error> {
        self.progress.phase("verify").await?;
        let mut stop = self.stop.clone();
        let (verified, versions) = tokio::select! {
            result = verify_with_versions(input) => result?,
            _ = cancelled(&mut stop) => return Err(Error::Cancelled),
        };
        if verified.region != self.profile.region {
            return Err(Error::Snapshot);
        }
        self.progress.target(versions).await?;
        self.write_report("verification.json", &verified).await?;
        Ok(verified)
    }
    pub(super) async fn verify_export(
        &self,
        output: &Path,
        files: usize,
        max_failed: usize,
    ) -> Result<Report, Error> {
        self.progress.phase("verify_export").await?;
        let mut stop = self.stop.clone();
        let (progress_tx, progress_rx) = watch::channel(VerificationProgress::default());
        let work = verify_with_progress(output, self.profile.region, max_failed, progress_tx);
        tokio::pin!(work);
        let report = loop {
            tokio::select! {
                result = &mut work => break result?,
                _ = cancelled(&mut stop) => return Err(Error::Cancelled),
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    let current = progress_rx.borrow().clone();
                    self.progress.record(Progress {
                        phase: "verify_export".into(),
                        completed: current.files as u64,
                        failed: 0,
                        total: Some(files as u64),
                        bytes: current.bytes,
                    }).await?;
                }
            }
        };
        self.write_report("export-verification.json", &report)
            .await?;
        Ok(report)
    }
}
/// The catalog counts as one file beside the assets. Missing files are in the outcome and not here, where a
/// failure would fail the job.
pub(super) fn input_progress(verified: &Verification) -> Progress {
    let files = verified.asset_files_verified as u64 + 1;
    Progress {
        phase: "verify".into(),
        completed: files,
        failed: 0,
        total: Some(files),
        bytes: verified.asset_bytes_verified,
    }
}
pub(super) fn export_progress(report: &Report) -> Progress {
    Progress {
        phase: "verify_export".into(),
        completed: report.files_verified as u64,
        failed: 0,
        total: Some(report.files_verified as u64),
        bytes: report.bytes_verified,
    }
}
