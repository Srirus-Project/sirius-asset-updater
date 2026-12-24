//! The worker threads of a run, and the work on one resource: byte budgets, staging directory, engine
//! dispatch and atomic publication.
use crate::{
    cache::{Cache, Identities},
    err,
    plan::Dependencies,
    Exporter,
};
use sirius_asset_catalog::{directory, AssetReceipt};
use sirius_asset_core::{log, provider::Provider, Error};
use sirius_asset_journal::report::ResourceReport;
use std::{
    collections::BTreeSet,
    fs,
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::sync_channel,
    },
};

/// What the workers of one run share.
pub(crate) struct Work<'a> {
    /// The verified download.
    pub(crate) input: &'a Path,
    /// The output directory of the run.
    pub(crate) root: &'a Path,
    pub(crate) key: u64,
    /// The position of a resource names its output directory.
    pub(crate) assets: &'a [&'a AssetReceipt],
    pub(crate) dependencies: &'a Dependencies,
    pub(crate) cache: Option<(&'a Cache, &'a Identities)>,
}

impl Exporter {
    /// Exports all resources. Every report goes to `record` as soon as its resource is done; an error of
    /// `record` ends the run.
    pub(crate) fn export_all(
        &self,
        work: &Work<'_>,
        mut record: impl FnMut(ResourceReport) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let config = &self.config;
        let workers = config
            .cpu
            .workers_for_cpus(config.concurrency, self.detected_cpus)?
            .min(work.assets.len());
        let stages = self.admission().effective_stage_limits()?;
        tracing::info!(
            target: log::EXPORT,
            workers,
            stage_auto_tune = stages.auto_tune,
            acb = stages.acb, usm = stages.usm, hca = stages.hca, image = stages.image,
            audio_encode = stages.audio_encode, video_encode = stages.video_encode,
            configured_workers = config.concurrency,
            auto_tune = config.cpu.auto_tune,
            "export resource worker pool"
        );
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let (send, recv) = sync_channel(workers);
            for _ in 0..workers {
                let send = send.clone();
                let next = &next;
                scope.spawn(move || {
                    while !self.cancel.load(Ordering::Relaxed) {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&asset) = work.assets.get(i) else {
                            break;
                        };
                        if send.send(self.export_one(work, i, asset)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send);
            for report in recv {
                record(report)?;
            }
            Ok(())
        })
    }
    /// Takes a resource from the cache or decodes it. Failures and panics end in its report.
    fn export_one(&self, work: &Work<'_>, i: usize, asset: &AssetReceipt) -> ResourceReport {
        let path = &asset.relative_path;
        let decode = || {
            let dependencies = work.dependencies.get(path);
            self.process_resource(work.input, work.root, asset, i, work.key, dependencies)
        };
        let result = catch_unwind(AssertUnwindSafe(|| match work.cache {
            Some((cache, identities)) => cache.process(&identities[path], work.root, i, decode),
            None => decode(),
        }));
        let error = match result {
            Ok(Ok(report)) => return report,
            Ok(Err(error)) => error.to_string(),
            Err(_) => "decoder worker panicked".into(),
        };
        ResourceReport {
            source: path.clone(),
            source_sha256: asset.stored_sha256.clone(),
            output_directory: format!("{i:05}"),
            errors: vec![error],
            ..ResourceReport::default()
        }
    }
    pub(crate) fn process_resource(
        &self,
        input: &Path,
        root: &Path,
        asset: &AssetReceipt,
        i: usize,
        key: u64,
        dependencies: Option<&BTreeSet<String>>,
    ) -> Result<ResourceReport, Error> {
        let mut weight = asset.bytes;
        if let Some(dependencies) =
            dependencies.filter(|_| self.budget.is_some() || self.runtime.budget.is_some())
        {
            for dependency in dependencies {
                let metadata = fs::symlink_metadata(input.join(directory::ASSETS).join(dependency))
                    .map_err(err)?;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    return Err(Error::Verification);
                }
                weight = weight.checked_add(metadata.len()).ok_or(Error::Size)?;
            }
        }
        let _local = self
            .budget
            .as_ref()
            .map(|budget| budget.acquire(weight, &self.cancel))
            .transpose()?;
        let _shared = self
            .runtime
            .budget
            .as_ref()
            .map(|budget| budget.acquire(weight, &self.cancel))
            .transpose()?;
        let work = tempfile::Builder::new()
            .prefix(".export-")
            .tempdir_in(root)
            .map_err(err)?;
        let path = input.join(directory::ASSETS).join(&asset.relative_path);
        let mut report = ResourceReport {
            source: asset.relative_path.clone(),
            output_directory: format!("{i:05}"),
            source_sha256: asset.stored_sha256.clone(),
            ..ResourceReport::default()
        };
        let result = (|| -> Result<(), Error> {
            if let Some(raw) = &self.config.raw_bundles {
                if self.rules.raw.contains(&asset.relative_path) {
                    self.copy_raw_bundle(&path, work.path(), asset, raw, &mut report)?;
                }
            }
            if self.config.raw_only() {
                return Ok(());
            }
            match asset.provider {
                Provider::EncryptedBundle | Provider::UnityBundle => self.unity(
                    &path,
                    work.path(),
                    key,
                    &mut report,
                    dependencies,
                    &input.join(directory::ASSETS),
                ),
                Provider::Cri => self.cri(&path, work.path(), key, &mut report),
            }
        })();
        if let Err(error) = result {
            report.errors.push(error.to_string());
        }
        if report.errors.is_empty() && self.config.retain_outputs {
            fs::rename(work.path(), root.join(format!("{i:05}"))).map_err(err)?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
