//! One export run: input checks, resource plan, worker pool, journal and summary.
use crate::{cache, err, recorder::write_json, ExportConfig, ExportRuntime, Exporter};
use sirius_asset_catalog::{Catalog, Receipt};
use sirius_asset_core::Error;
use sirius_asset_core::{cancel::cancelled, log, provider::Provider};
use sirius_asset_journal::{report::ResourceReport, summary::ExportSummary};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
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
        receipt: Receipt,
        key: u64,
    ) -> Result<ExportSummary, Error> {
        let catalog = Catalog::parse(&fs::read(input.join("catalog_main.bin")).map_err(err)?)?;
        let (remote, placeholder) = receipt.remote()?;
        let plan = catalog.plan_with(&remote, placeholder.as_deref())?;
        let by_id: BTreeMap<_, _> = plan
            .assets
            .iter()
            .filter(|a| a.provider != Provider::Cri)
            .flat_map(|a| {
                a.locations
                    .iter()
                    .map(move |id| (*id, a.relative_path.clone()))
            })
            .collect();
        let mut dependencies = BTreeMap::<String, std::collections::BTreeSet<String>>::new();
        for location in &catalog.locations {
            if let Some(owner) = location.dependencies.first().and_then(|id| by_id.get(id)) {
                let set = dependencies.entry(owner.clone()).or_default();
                for id in &location.dependencies {
                    if let Some(path) = by_id.get(id) {
                        if path != owner {
                            set.insert(path.clone());
                        }
                    }
                }
            }
        }
        let cache = cache::Cache::open(
            &self.config,
            &self.cancel,
            &input,
            &root,
            &receipt.snapshot,
            key,
        )?;
        let update = receipt.update.ok_or(Error::Verification)?;
        let hashes: BTreeMap<_, _> = update
            .assets
            .iter()
            .map(|a| (a.relative_path.clone(), a.stored_sha256.clone()))
            .collect();
        let mut cache_ids = BTreeMap::new();
        if let Some(cache) = &cache {
            for asset in &update.assets {
                let mut dep_hashes = BTreeMap::new();
                if let Some(paths) = dependencies.get(&asset.relative_path) {
                    for path in paths {
                        dep_hashes.insert(
                            path.clone(),
                            hashes.get(path).ok_or(Error::Verification)?.clone(),
                        );
                    }
                }
                cache_ids.insert(
                    asset.relative_path.clone(),
                    cache.identity(asset, &dep_hashes)?,
                );
            }
        }
        let complete_selection =
            catalog.select(&update.selection)?.locations.len() == catalog.locations.len();
        let mut assets = update.assets;
        let catalog_files = plan.assets.len();
        assets.retain(|a| self.config.selection.provider(a.provider));
        if !self.config.paths.is_empty() {
            let selected: std::collections::BTreeSet<_> = self.config.paths.iter().collect();
            assets.retain(|a| selected.contains(&a.relative_path));
            if assets.len() != selected.len() {
                return Err(Error::AssetPath);
            }
        }
        if self.config.raw_only() {
            assets.retain(|a| {
                self.config
                    .raw_bundles
                    .as_ref()
                    .is_some_and(|r| r.matches(a.provider, &a.relative_path))
            });
        }
        if assets.is_empty() {
            return Err(Error::Selection);
        }
        let mut summary = ExportSummary {
            raw_bundles: self.config.raw_bundles.clone(),
            full_export: !self.config.raw_only()
                && complete_selection
                && assets.len() == catalog_files
                && self.config.selection.full()
                && self.config.read_kinds.is_native()
                && self.config.cri.full(),
            selection: self.config.selection.clone(),
            read_kinds: self.config.read_kinds.clone(),
            cri: self.config.cri.clone(),
            image: self.config.image.clone(),
            audio: self.config.audio.clone(),
            video: self.config.video,
            media_backend: self.config.media_backend,
            full_catalog: complete_selection && assets.len() == catalog_files,
            schema_version: 4,
            region: receipt.snapshot.region.unwrap_or_default(),
            platform: receipt.snapshot.platform.clone(),
            input_files: assets.len(),
            catalog_files,
            catalog_sha256: receipt.sha256.clone(),
            retained: self.config.retain_outputs,
            ..ExportSummary::default()
        };
        let mut journal = fs::File::create(root.join("resources.jsonl")).map_err(err)?;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = self
            .config
            .cpu
            .workers_for_cpus(self.config.concurrency, self.detected_cpus)?
            .min(assets.len());
        let stages = self.admission().effective_stage_limits()?;
        tracing::info!(
            target: log::EXPORT,
            workers,
            stage_auto_tune = stages.auto_tune,
            acb = ?stages.acb, usm = ?stages.usm, hca = ?stages.hca, image = ?stages.image,
            audio_encode = ?stages.audio_encode, video_encode = ?stages.video_encode,
            configured_workers = self.config.concurrency,
            auto_tune = self.config.cpu.auto_tune,
            "export resource worker pool"
        );
        std::thread::scope(|scope| -> Result<(), Error> {
            let (send, recv) = std::sync::mpsc::sync_channel(workers);
            for _ in 0..workers {
                let send = send.clone();
                let assets = &assets;
                let next = &next;
                let input = &input;
                let dependencies = &dependencies;
                let root = &root;
                let cache = &cache;
                let cache_ids = &cache_ids;
                scope.spawn(move || loop {
                    if self.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(asset) = assets.get(i) else {
                        break;
                    };
                    let report =
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let decode = || {
                                self.process_resource(
                                    input,
                                    root,
                                    asset,
                                    i,
                                    key,
                                    dependencies.get(&asset.relative_path),
                                )
                            };
                            if let Some(cache) = cache {
                                cache.process(&cache_ids[&asset.relative_path], root, i, decode)
                            } else {
                                decode()
                            }
                        })) {
                            Ok(Ok(report)) => report,
                            result => ResourceReport {
                                source: asset.relative_path.clone(),
                                source_sha256: asset.stored_sha256.clone(),
                                output_directory: format!("{i:05}"),
                                errors: vec![match result {
                                    Ok(Err(error)) => error.to_string(),
                                    _ => "decoder worker panicked".into(),
                                }],
                                ..ResourceReport::default()
                            },
                        };
                    if send.send(report).is_err() {
                        break;
                    }
                });
            }
            drop(send);
            for report in recv {
                if report.errors.is_empty() {
                    summary.succeeded += 1;
                    summary.cache_hits += usize::from(report.cache_hit);
                } else {
                    summary.failed += 1;
                }
                summary.unity_objects += report.objects;
                summary.selected_unity_objects += report.selected_objects;
                summary.skipped_unity_objects += report.skipped_objects;
                for output in &report.outputs {
                    summary.output_files += 1;
                    summary.output_bytes += output.bytes;
                    *summary.payloads.entry(output.kind.clone()).or_default() += 1;
                }
                journal
                    .write_all(&sonic_rs::to_vec(&report).map_err(err)?)
                    .map_err(err)?;
                journal.write_all(b"\n").map_err(err)?;
                journal.flush().map_err(err)?;
                let completed = summary.succeeded + summary.failed;
                if completed.is_multiple_of(25) || !report.errors.is_empty() {
                    tracing::info!(
                        target: log::EXPORT,
                        stage = "export",
                        completed,
                        total = assets.len(),
                        failed = summary.failed,
                        bytes = summary.output_bytes,
                        "Resource export progress"
                    );
                }
                let media = &self.counters;
                summary.ffi_conversions = media.ffi_conversions.load(Ordering::Relaxed);
                summary.media_fallbacks = media.fallbacks.load(Ordering::Relaxed);
                summary.media_retries = media.retries.load(Ordering::Relaxed);
                write_json(&root.join("summary.json"), &summary)?;
            }
            Ok(())
        })?;
        summary.complete = summary.failed == 0
            && summary.succeeded == summary.input_files
            && summary.output_files > 0;
        write_json(&root.join("summary.json"), &summary)?;
        Ok(summary)
    }
}

#[cfg(test)]
mod tests;
