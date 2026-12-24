//! One export run: checks of its input and tools, then plan, cache, workers and journal on a blocking thread.
use crate::{
    cache::{Cache, Identities},
    err,
    journal::Journal,
    plan,
    worker::Work,
    ExportConfig, ExportRuntime, Exporter,
};
use sirius_asset_catalog::{Catalog, Receipt};
use sirius_asset_core::{cancel::cancelled, Error};
use sirius_asset_journal::summary::ExportSummary;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::Ordering,
};

impl ExportConfig {
    /// Runs until it is done or the process is interrupted.
    pub async fn run(self) -> Result<ExportSummary, Error> {
        let (stop, receiver) = tokio::sync::watch::channel(false);
        let work = self.run_controlled(ExportRuntime::default(), receiver);
        tokio::pin!(work);
        tokio::select! {
            result = &mut work => result,
            signal = tokio::signal::ctrl_c() => {
                signal.map_err(err)?;
                let _ = stop.send(true);
                work.await
            }
        }
    }
    /// Runs as one job of a process, within its `runtime` limits, until `stop` is raised.
    ///
    /// The caller must await this future after requesting cancellation. The exporter
    /// joins its blocking workers (and their media subprocesses) before returning.
    pub async fn run_controlled(
        self,
        runtime: ExportRuntime,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> Result<ExportSummary, Error> {
        self.validate()?;
        if *stop.borrow() {
            return Err(Error::Cancelled);
        }
        let key = if self.raw_only() {
            0
        } else {
            std::env::var(&self.cri_key_env)
                .map_err(|_| Error::Secret)?
                .parse::<u64>()
                .map_err(|_| Error::Secret)?
        };
        let input = fs::canonicalize(&self.input).map_err(err)?;
        let verified = tokio::select! {
            result = sirius_asset_catalog::verify::verify(&input) => result?,
            _ = cancelled(&mut stop) => return Err(Error::Cancelled),
        };
        if verified.asset_files_verified != verified.planned_remote_files
            || verified.asset_files_verified == 0
        {
            return Err(Error::Verification);
        }
        let receipt: Receipt =
            sonic_rs::from_slice(&fs::read(input.join("receipt.json")).map_err(err)?)
                .map_err(err)?;
        if !self.raw_only()
            && !Command::new(&self.ffmpeg)
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(err)?
                .success()
        {
            return Err(Error::Config);
        }
        fs::create_dir(&self.output).map_err(err)?;
        let root = fs::canonicalize(&self.output).map_err(err)?;
        if root.starts_with(&input) {
            return Err(Error::Config);
        }
        let exporter = Exporter::new(self, runtime);
        let cancel = exporter.cancel.clone();
        let mut job =
            tokio::task::spawn_blocking(move || exporter.execute(input, root, receipt, key));
        tokio::select! {
            result = &mut job => result.map_err(err)?,
            _ = cancelled(&mut stop) => {
                cancel.store(true, Ordering::Relaxed);
                let _ = job.await;
                Err(Error::Cancelled)
            }
        }
    }
}
impl Exporter {
    fn execute(
        &self,
        input: PathBuf,
        root: PathBuf,
        mut receipt: Receipt,
        key: u64,
    ) -> Result<ExportSummary, Error> {
        let catalog = Catalog::parse(&fs::read(input.join("catalog_main.bin")).map_err(err)?)?;
        let (remote, placeholder) = receipt.remote()?;
        let plan = catalog.plan_with(&remote, placeholder.as_deref())?;
        let dependencies = plan::dependencies(&catalog, &plan);
        let cache = Cache::open(
            &self.config,
            &self.cancel,
            &input,
            &root,
            &receipt.snapshot,
            key,
        )?;
        let update = receipt.update.take().ok_or(Error::Verification)?;
        let identities = match &cache {
            Some(cache) => cache.identities(&update.assets, &dependencies)?,
            None => Identities::new(),
        };
        let whole_catalog =
            catalog.select(&update.selection)?.locations.len() == catalog.locations.len();
        let assets = self.config.selected(update.assets)?;
        let summary = self
            .config
            .summary(&receipt, assets.len(), plan.assets.len(), whole_catalog);
        let mut journal = Journal::create(&root, summary)?;
        let work = Work {
            input: &input,
            root: &root,
            key,
            assets: &assets,
            dependencies: &dependencies,
            cache: cache.as_ref().map(|cache| (cache, &identities)),
        };
        self.export_all(&work, |report| journal.add(&report, &self.counters))?;
        journal.finish()
    }
}

#[cfg(test)]
mod tests;
