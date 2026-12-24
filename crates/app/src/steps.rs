//! The pipeline of one job: download, verify, export, verify the export, publish.
mod download;
mod export;
mod publish;
mod verify;

use crate::{
    documents,
    gates::Gates,
    profiles::{self, Profile},
    progress::Reporter,
    state::State,
};
use sirius_asset_core::{identity::AppIdentity, Error};
use sirius_asset_jobs::{ExportOutcome, Job, Operation, Outcome, Progress};
use std::path::{Path, PathBuf};
use tokio::sync::watch;

/// What the steps of one job share.
struct Run<'a> {
    identity: AppIdentity,
    gates: &'a Gates,
    job: &'a Job,
    profile: &'a Profile,
    /// The job's own output directory.
    root: PathBuf,
    progress: Reporter<'a>,
    /// Raises `stop` when a step fails while its blocking workers still run.
    cancel: watch::Sender<bool>,
    stop: watch::Receiver<bool>,
}
impl State {
    pub(crate) async fn pipeline(
        &self,
        job: &Job,
        cancel: watch::Sender<bool>,
        stop: watch::Receiver<bool>,
    ) -> Result<Outcome, Error> {
        if *stop.borrow() {
            return Err(Error::Cancelled);
        }
        let config = &self.config;
        let profile = profiles::select(&config.profiles, &job.request).ok_or(Error::Config)?;
        let root = config
            .output_directory
            .join(job.request.region.name())
            .join(&job.id);
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|_| Error::Io)?;
        let run = Run {
            identity: self.identity,
            gates: &self.gates,
            job,
            profile,
            root,
            progress: Reporter::new(&self.store, &job.id),
            cancel,
            stop,
        };
        run.all().await
    }
}
impl Run<'_> {
    async fn all(&self) -> Result<Outcome, Error> {
        let operation = self.job.request.operation;
        let input = if operation == Operation::Update {
            self.download().await?
        } else {
            self.profile.input.clone().ok_or(Error::Config)?
        };
        let verification = self.verify_input(&input).await?;
        let mut last = verify::input_progress(&verification);
        let mut outcome = Outcome {
            verification,
            export: None,
            publication_id: None,
        };
        if operation != Operation::Verify {
            if let Some(path) = &self.profile.export_config {
                last = self.produce(path, input, &mut outcome).await?;
            }
        }
        if *self.stop.borrow() {
            return Err(Error::Cancelled);
        }
        self.progress.record(last).await?;
        Ok(outcome)
    }
    /// Exports `input`, then verifies and publishes what the export keeps. Fills in `outcome`
    /// and returns the final counters of the last step.
    async fn produce(
        &self,
        export: &Path,
        input: PathBuf,
        outcome: &mut Outcome,
    ) -> Result<Progress, Error> {
        self.progress.phase("export").await?;
        let config = documents::export(self.profile, export)?;
        let storage = self
            .profile
            .storage_config
            .as_deref()
            .map(documents::storage)
            .transpose()?;
        // Partial publication is opt-in per storage layout; without storage every
        // failed resource fails the job.
        let max_failed = storage
            .as_ref()
            .map_or(0, sirius_asset_storage::Config::max_failed_resources);
        let output = self.root.join("exports");
        let summary = self.export(config, input, &output, max_failed).await?;
        // Export must describe the catalog already verified by this job.
        let verified = &outcome.verification;
        if summary.catalog_sha256 != verified.catalog_sha256
            || summary.region != verified.region
            || summary.platform != verified.platform
            || summary.full_catalog != verified.full_catalog
        {
            return Err(Error::Verification);
        }
        outcome.export = Some(ExportOutcome {
            full_export: summary.full_export,
            retained: summary.retained,
            files: summary.output_files,
            bytes: summary.output_bytes,
            failed: summary.failed,
        });
        if !summary.retained {
            return Ok(export::progress(&summary));
        }
        let report = self
            .verify_export(&output, summary.output_files, max_failed)
            .await?;
        let Some(storage) = storage else {
            return Ok(verify::export_progress(&report));
        };
        let publication = self
            .publish(storage, &output, &outcome.verification)
            .await?;
        outcome.publication_id = Some(publication.id.clone());
        if publication.local_removed {
            if let Some(export) = &mut outcome.export {
                export.retained = false;
            }
        }
        publish::progress(&publication)
    }
    /// Stores the report of a step beside its results.
    async fn write_report(&self, name: &str, report: &impl serde::Serialize) -> Result<(), Error> {
        tokio::fs::write(
            self.root.join(name),
            sonic_rs::to_vec_pretty(report).map_err(|_| Error::Io)?,
        )
        .await
        .map_err(|_| Error::Io)
    }
}
