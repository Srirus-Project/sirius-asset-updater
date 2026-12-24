//! The pipeline of one job: download, verify, export, verify the export, publish.
mod download;
mod export;
mod follow;
mod publish;
mod verify;

use crate::{
    documents::{Documents, ExportSettings, Settings},
    gates::Gates,
    profiles::{self, Profile},
    progress::Reporter,
    state::State,
};
use sirius_asset_core::{identity::AppIdentity, Error};
use sirius_asset_jobs::{ExportOutcome, Job, Outcome, Progress};
use std::path::PathBuf;
use tokio::sync::watch;

/// What the steps of one job share.
struct Run<'a> {
    identity: AppIdentity,
    gates: &'a Gates,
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
        // Before the first directory and the first request: a wrong document costs nothing, and a later
        // change of one waits for the next job.
        let settings = Documents::read(profile, job.request.operation).settings()?;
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
            profile,
            root,
            progress: Reporter::new(&self.store, &job.id),
            cancel,
            stop,
        };
        run.all(settings).await
    }
}
impl Run<'_> {
    async fn all(&self, settings: Settings) -> Result<Outcome, Error> {
        let input = match settings.download {
            Some(config) => self.download(config).await?,
            None => self.profile.input.clone().ok_or(Error::Config)?,
        };
        let verification = self.verify_input(&input).await?;
        let mut last = verify::input_progress(&verification);
        let mut outcome = Outcome {
            verification,
            export: None,
            publication_id: None,
        };
        if let Some(export) = settings.export {
            last = self.produce(export, input, &mut outcome).await?;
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
        settings: ExportSettings,
        input: PathBuf,
        outcome: &mut Outcome,
    ) -> Result<Progress, Error> {
        self.progress.phase("export").await?;
        let ExportSettings {
            config,
            max_failed,
            storage,
        } = settings;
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
            return Ok(export::progress(&(&summary).into()));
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
