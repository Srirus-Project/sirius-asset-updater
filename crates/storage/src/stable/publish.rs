//! Updates the published tree in a fixed order that leaves `version.json` for last.
use super::{manifest, version, StablePlan};
use crate::{
    backend::storage_error, destination::Destination, progress::Reporter, runtime::Publisher,
    target::StableCounts, upload::controlled,
};
use futures_util::stream;
use sirius_asset_core::{region::Region, Error};
use sirius_asset_journal::verify::{self, Object};
use std::{path::Path, time::Duration};
use tokio::sync::watch;

const SUMMARY: &str = "_sirius/summary.json";

/// The publication an update belongs to.
pub(crate) struct Context<'a> {
    pub(crate) input: &'a Path,
    pub(crate) region: Region,
    pub(crate) id: &'a str,
    pub(crate) report: &'a verify::Report,
}

impl Publisher<'_> {
    /// Publish readable keys in place under the prefix: upload new or changed files (compared with
    /// the previous manifest), optionally prune files the export no longer produces, then write
    /// `_sirius/files.jsonl`, `_sirius/summary.json` and finally `_sirius/version.json`.
    pub(crate) async fn publish_stable(
        &self,
        destination: &Destination,
        stable: &StablePlan,
        context: &Context<'_>,
        stop: &mut watch::Receiver<bool>,
        progress: &mut Reporter,
    ) -> Result<StableCounts, Error> {
        let plan = &stable.plan;
        let previous = self.previous_manifest(destination, stop).await?;
        let changed = manifest::changed(plan, &previous);
        let carried = manifest::carried_forward(plan, &previous);
        let published = || plan.entries.iter().chain(carried.iter().copied());
        let mut counts = StableCounts {
            files: plan.entries.len(),
            uploaded: changed.len(),
            unchanged: plan.entries.len() - changed.len(),
            deduplicated: plan.deduplicated,
            renamed: plan.renamed,
            failed_resources: plan.failed_sources.len(),
            carried_forward: carried.len(),
            ..StableCounts::default()
        };
        progress.advance(counts.unchanged as u64, 0)?;
        let uploads: Vec<_> = changed
            .into_iter()
            .map(|e| {
                let object = Object {
                    path: e.local.clone(),
                    bytes: e.bytes,
                    sha256: e.sha256.clone(),
                };
                Ok((e.path.clone(), object))
            })
            .collect();
        self.upload_all(
            destination,
            context.input,
            stream::iter(uploads),
            stop,
            progress,
        )
        .await?;
        if stable.options.prune {
            for path in manifest::stale(&previous, published()) {
                self.delete(destination, path, stop).await?;
                counts.pruned += 1;
            }
        }
        let entries = manifest::encode(published())?;
        let reference = manifest::Reference::to(&entries);
        self.write_at(destination, manifest::PATH, entries, stop)
            .await?;
        let summary = tokio::fs::read(context.input.join("summary.json"))
            .await
            .map_err(|_| Error::Io)?;
        self.write_at(destination, SUMMARY, summary, stop).await?;
        // Consumers start with `version.json`: it names the manifest that describes the tree.
        let bytes = published().map(|e| e.bytes).sum();
        let release = self.runtime.release.as_ref();
        let version = version::encode(context, release, &reference, &counts, bytes)?;
        self.write_at(destination, version::PATH, version, stop)
            .await?;
        progress.advance(3, 0)?;
        Ok(counts)
    }
    async fn delete(
        &self,
        destination: &Destination,
        path: &str,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let key = destination.key(path);
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(self.config.object_timeout_seconds);
        controlled(
            async {
                destination
                    .operator()
                    .delete(&key)
                    .await
                    .map_err(storage_error)
            },
            stop,
            deadline,
        )
        .await
    }
}
