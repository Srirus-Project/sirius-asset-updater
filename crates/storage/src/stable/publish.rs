//! Updates the published tree in a fixed order. Whatever step fails, the next publication finds out
//! which objects it cannot trust.
use super::{manifest, version, StablePlan};
use crate::{
    backend::storage_error, destination::Destination, progress::Reporter, runtime::Publisher,
    target::StableCounts, upload::controlled,
};
use futures_util::stream;
use sirius_asset_core::{region::Region, Error};
use sirius_asset_journal::{
    directory,
    verify::{self, Object},
};
use std::{borrow::Cow, path::Path, time::Duration};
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
    /// Publish readable keys in place under the prefix:
    ///
    /// 1. put the keys that are going to change on the pending list;
    /// 2. upload the files that are new, changed or uncertain;
    /// 3. write `_sirius/files.jsonl`, `_sirius/summary.json` and `_sirius/version.json`;
    /// 4. optionally prune the files that the export no longer produces;
    /// 5. remove the pending list.
    ///
    /// Without a change of any object there is no list to write or remove.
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
        let mut pending = self.pending_keys(destination, stop).await?;
        let changed = manifest::changed(plan, &previous, &pending);
        let carried = self
            .carried_forward(destination, plan, &previous, &pending, stop)
            .await?;
        let published = || plan.entries.iter().chain(carried.iter().map(Cow::as_ref));
        let stale = if stable.options.prune {
            manifest::stale(&previous, &pending, published())
        } else {
            Vec::new()
        };
        let counts = StableCounts {
            files: plan.entries.len(),
            uploaded: changed.len(),
            unchanged: plan.entries.len() - changed.len(),
            pruned: stale.len(),
            deduplicated: plan.deduplicated,
            renamed: plan.renamed,
            failed_resources: plan.failed_sources.len(),
            carried_forward: carried.len(),
        };
        progress.advance(counts.unchanged as u64, 0)?;
        let uploaded = changed.iter().map(|e| e.path.as_str());
        let affected = uploaded.chain(stale.iter().map(String::as_str));
        self.announce(destination, &mut pending, affected, stop)
            .await?;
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
        let entries = manifest::encode(published())?;
        let reference = manifest::Reference::to(&entries);
        self.write_at(destination, manifest::PATH, entries, stop)
            .await?;
        let summary = tokio::fs::read(context.input.join(directory::SUMMARY))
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
        // No manifest lists these files any more, so an interruption leaves too many and not too few.
        for path in &stale {
            self.delete(destination, path, stop).await?;
        }
        self.settle(destination, &pending, stop).await?;
        Ok(counts)
    }
    pub(super) async fn delete(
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
