//! One export run: checks of its input and tools, then plan, cache, workers and journal on a blocking thread.
use crate::{
    cache::{Cache, Identities},
    config::Compiled,
    err,
    journal::Journal,
    plan::{self, Selected},
    worker::Work,
    ExportConfig, ExportRuntime, Exporter,
};
use sirius_asset_catalog::{Catalog, Receipt};
use sirius_asset_core::{cancel::cancelled, Error};
use sirius_asset_journal::{report::ResourceReport, summary::ExportSummary};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::Ordering,
};

impl ExportConfig {
    /// Runs within the `runtime` limits of the process until it is done or `stop` is raised.
    ///
    /// The caller must await this future after requesting cancellation. The exporter
    /// joins its blocking workers (and their media subprocesses) before returning.
    pub async fn run(
        self,
        runtime: ExportRuntime,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> Result<ExportSummary, Error> {
        let compiled = self.checked()?;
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
        // Every planned file is there or was left out by the download, and a catalog alone has nothing.
        if verified.asset_files_verified + verified.asset_files_missing
            != verified.planned_remote_files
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
        let mut job = tokio::task::spawn_blocking(move || {
            exporter.execute(input, root, receipt, key, compiled)
        });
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
        mut self,
        input: PathBuf,
        root: PathBuf,
        mut receipt: Receipt,
        key: u64,
        compiled: Compiled,
    ) -> Result<ExportSummary, Error> {
        let catalog = Catalog::parse(&fs::read(input.join("catalog_main.bin")).map_err(err)?)?;
        let (remote, placeholder) = receipt.remote()?;
        let plan = catalog.plan_with(&remote, placeholder.as_deref())?;
        let mut dependencies = plan::dependencies(&catalog, &plan);
        let cache = Cache::open(
            &self.config,
            &self.cancel,
            &input,
            &root,
            &receipt.snapshot,
            key,
        )?;
        let update = receipt.update.take().ok_or(Error::Verification)?;
        let Selected {
            assets,
            missing,
            raw,
        } = self.config.selected(
            compiled.raw.as_ref(),
            &update.assets,
            &update.missing,
            &dependencies,
        )?;
        let identities = match &cache {
            Some(cache) => {
                cache.identities(&update.assets, &update.missing, &dependencies, &raw)?
            }
            None => Identities::new(),
        };
        self.raw = raw;
        self.image_rules = compiled.image_rules.clone();
        // A bundle is decoded with what is there of its dependencies, and fails if that is not enough.
        plan::leave_out(&mut dependencies, &update.missing);
        let whole_catalog =
            catalog.select(&update.selection)?.locations.len() == catalog.locations.len();
        let summary = self.config.summary(
            &receipt,
            assets.len() + missing.len(),
            plan.assets.len(),
            whole_catalog,
        );
        let mut journal = Journal::create(&root, summary, compiled.image_rules)?;
        for (i, file) in (assets.len()..).zip(missing) {
            let directory = format!("{i:05}");
            let report = ResourceReport::missing(&file.relative_path, directory, file.http_status);
            journal.add(&report, &self.counters)?;
        }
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
