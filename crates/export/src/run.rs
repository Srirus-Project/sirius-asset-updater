//! One export run: checks of its input and tools, then plan, cache, workers and journal on a blocking thread.
use crate::{
    cache::{Cache, Identities},
    config::Compiled,
    err,
    journal::Journal,
    plan::{self, Selected},
    progress::{Progress, Watcher},
    runtime::Rules,
    worker::Work,
    ExportConfig, ExportRuntime, Exporter,
};
use sirius_asset_catalog::{verify, Catalog, Receipt};
use sirius_asset_core::{cancel::cancelled, Error};
use sirius_asset_journal::{report::ResourceReport, summary::ExportSummary};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::watch;

impl ExportConfig {
    /// Runs within the `runtime` limits of the process until it is done or `stop` is raised.
    ///
    /// The caller must await this future after requesting cancellation. The exporter
    /// joins its blocking workers (and their media subprocesses) before returning.
    pub async fn run(
        self,
        runtime: ExportRuntime,
        stop: watch::Receiver<bool>,
    ) -> Result<ExportSummary, Error> {
        self.watched(runtime, stop, None).await
    }
    /// The same, and `progress` changes with every resource that is done.
    pub async fn run_with_progress(
        self,
        runtime: ExportRuntime,
        stop: watch::Receiver<bool>,
        progress: watch::Sender<Progress>,
    ) -> Result<ExportSummary, Error> {
        self.watched(runtime, stop, Some(progress)).await
    }
    async fn watched(
        self,
        runtime: ExportRuntime,
        mut stop: watch::Receiver<bool>,
        watcher: Watcher,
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
        let download = tokio::select! {
            result = verify::read(&input) => result?,
            _ = cancelled(&mut stop) => return Err(Error::Cancelled),
        };
        // Every planned file is there or was left out by the download, and a catalog alone has nothing.
        let verified = &download.report;
        if verified.asset_files_verified + verified.asset_files_missing
            != verified.planned_remote_files
            || verified.asset_files_verified == 0
        {
            return Err(Error::Verification);
        }
        let cancel = Arc::<AtomicBool>::default();
        let run = Run {
            config: self,
            compiled,
            runtime,
            key,
            input,
            receipt: download.receipt,
            catalog: download.catalog,
            watcher,
            cancel: cancel.clone(),
        };
        let mut job = tokio::task::spawn_blocking(move || run.execute());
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

/// Everything that the blocking part of a run works with.
struct Run {
    config: ExportConfig,
    compiled: Compiled,
    runtime: ExportRuntime,
    /// Of CRI media; 0 if the run decodes nothing.
    key: u64,
    /// The directory of the verified download, with its receipt and its catalog.
    input: PathBuf,
    receipt: Receipt,
    catalog: Catalog,
    watcher: Watcher,
    cancel: Arc<AtomicBool>,
}
impl Run {
    fn execute(self) -> Result<ExportSummary, Error> {
        let config = &self.config;
        if !config.raw_only() {
            config
                .ffmpeg()
                .check(config.media_timeout(), &self.cancel)?;
        }
        fs::create_dir(&config.output).map_err(err)?;
        let root = fs::canonicalize(&config.output).map_err(err)?;
        if root.starts_with(&self.input) {
            return Err(Error::Config);
        }
        self.export(root)
    }
    /// Fills the empty directory `root`.
    fn export(self, root: PathBuf) -> Result<ExportSummary, Error> {
        let Self {
            config,
            compiled,
            runtime,
            key,
            input,
            receipt,
            catalog,
            watcher,
            cancel,
        } = self;
        let (remote, placeholder) = receipt.remote()?;
        let plan = catalog.plan_with(&remote, placeholder.as_deref())?;
        let mut dependencies = plan::dependencies(&catalog, &plan);
        let cache = Cache::open(&config, &cancel, &input, &root, &receipt.snapshot, key)?;
        let update = receipt.update.as_ref().ok_or(Error::Verification)?;
        let Selected {
            assets,
            missing,
            raw,
        } = config.selected(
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
        // A bundle is decoded with what is there of its dependencies, and fails if that is not enough.
        plan::leave_out(&mut dependencies, &update.missing);
        let whole_catalog =
            catalog.select(&update.selection)?.locations.len() == catalog.locations.len();
        let summary = config.summary(
            &receipt,
            assets.len() + missing.len(),
            plan.assets.len(),
            whole_catalog,
        );
        let images = compiled.image_rules;
        let mut journal = Journal::create(&root, summary, images.clone(), watcher)?;
        let exporter = Exporter::new(config, runtime, Rules { raw, images }, cancel);
        for (i, file) in (assets.len()..).zip(missing) {
            let directory = format!("{i:05}");
            let report = ResourceReport::missing(&file.relative_path, directory, file.http_status);
            journal.add(&report, &exporter.counters)?;
        }
        let work = Work {
            input: &input,
            root: &root,
            key,
            assets: &assets,
            dependencies: &dependencies,
            cache: cache.as_ref().map(|cache| (cache, &identities)),
        };
        exporter.export_all(&work, |report| journal.add(&report, &exporter.counters))?;
        journal.finish()
    }
}

#[cfg(test)]
mod tests;
