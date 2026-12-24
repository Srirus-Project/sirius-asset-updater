//! One publication: verify the export, update every provider, then close the publication.
use super::{
    config::{Config, Provider},
    destination::Destination,
    inventory,
    progress::{Reporter, UploadProgress},
    runtime::{PublishRuntime, Publisher},
    stable::{self, StablePlan},
    target::Publication,
};
use sirius_asset_core::{cancel::cancelled, region::Region, Error};
use sirius_asset_journal::verify::{self, VerifiedExport};
use std::path::Path;
use tokio::sync::watch;

impl Config {
    /// Publish as the only work of a process, until it is done or `stop` is raised.
    pub async fn publish(
        &self,
        input: &Path,
        region: Region,
        stop: watch::Receiver<bool>,
    ) -> Result<Publication, Error> {
        self.publish_with(input, region, &PublishRuntime::default(), stop, None)
            .await
    }
    /// Publish as one job of a process: with its runtime values, and with a channel that receives
    /// every change of the progress.
    pub async fn publish_with(
        &self,
        input: &Path,
        region: Region,
        runtime: &PublishRuntime,
        mut stop: watch::Receiver<bool>,
        progress_channel: Option<watch::Sender<UploadProgress>>,
    ) -> Result<Publication, Error> {
        if region == Region::Cn {
            return Err(Error::ReservedRegion);
        }
        let resolved = self.resolved(region)?;
        resolved.validate_resolved()?;
        self.stable_targets(region)?;
        let verified = tokio::select! {
            result = verify::prepare_partial(input, region, resolved.max_failed_resources()) => result?,
            _ = cancelled(&mut stop) => return Err(Error::Cancelled),
        };
        let input = tokio::fs::canonicalize(input)
            .await
            .map_err(|_| Error::Io)?;
        let id = uuid::Uuid::new_v4().to_string();
        let mut destinations = Vec::new();
        for provider in &resolved.providers {
            destinations.push(Destination::open(provider, &input, region, &id)?);
        }
        let plans = stable_plans(&resolved.providers, &input, &verified).await?;
        let mut progress = Reporter::new(object_count(&plans, &verified)?, progress_channel);
        let context = stable::Context {
            input: &input,
            region,
            id: &id,
            report: &verified.report,
        };
        let publisher = Publisher {
            config: self,
            runtime,
        };
        // Before the first write to any of them, so that a refusal leaves all as they were.
        for (destination, plan) in destinations.iter().zip(&plans) {
            if plan.is_some() {
                publisher
                    .check_owner(destination, region, &mut stop)
                    .await?;
            }
        }
        let (mut files, mut bytes) = (0, 0);
        let providers = destinations.len();
        for (index, (destination, plan)) in destinations.iter_mut().zip(&plans).enumerate() {
            progress.phase(format!("publish_upload_{}_of_{providers}", index + 1));
            (files, bytes) = match plan {
                Some(plan) => {
                    let counts = publisher
                        .publish_stable(destination, plan, &context, &mut stop, &mut progress)
                        .await?;
                    destination.target.stable = Some(counts);
                    (counts.files, plan.bytes())
                }
                None => {
                    let inventory = verified.inventory.path();
                    publisher
                        .publish_versioned(destination, &input, inventory, &stop, &mut progress)
                        .await?
                }
            };
        }
        progress.phase("publish_markers");
        // Stable layouts have `_sirius/version.json` as their marker, which is written above.
        let marker = sonic_rs::to_vec(&verified.report).map_err(|_| Error::Verification)?;
        for (destination, plan) in destinations.iter().zip(&plans) {
            if plan.is_none() {
                publisher
                    .write_completion_marker(destination, marker.clone(), &mut stop)
                    .await?;
            }
        }
        if *stop.borrow() {
            return Err(Error::Cancelled);
        }
        if self.remove_local_after_upload {
            progress.phase("publish_cleanup");
            remove_published(&input, &verified.report, &mut stop).await?;
        }
        progress.phase("publish");
        Ok(Publication {
            schema_version: 1,
            id,
            region,
            files,
            bytes,
            providers: destinations.into_iter().map(|d| d.target).collect(),
            local_removed: self.remove_local_after_upload,
        })
    }
}

/// The readable key plan of every provider with a stable layout.
async fn stable_plans(
    providers: &[Provider],
    input: &Path,
    verified: &VerifiedExport,
) -> Result<Vec<Option<StablePlan>>, Error> {
    let mut plans = Vec::new();
    for provider in providers {
        let layout = &provider.layout;
        plans.push(match layout.stable() {
            Some(options) => Some(StablePlan::read(input, options, layout.prune()).await?),
            None => None,
        });
    }
    if plans.iter().any(Option::is_some) {
        let inventory = inventory::digests(verified.inventory.path()).await?;
        for plan in plans.iter().flatten() {
            plan.check(&inventory)?;
        }
    }
    Ok(plans)
}

/// Objects of all providers: the export's files, plus its two receipts for a versioned layout or
/// the three `_sirius` files that stay for a stable one.
fn object_count(plans: &[Option<StablePlan>], verified: &VerifiedExport) -> Result<u64, Error> {
    plans
        .iter()
        .map(|plan| match plan {
            Some(plan) => (plan.files() as u64).checked_add(3),
            None => (verified.report.files_verified as u64).checked_add(2),
        })
        .try_fold(0_u64, |sum, n| n.and_then(|n| sum.checked_add(n)))
        .ok_or(Error::Size)
}

/// Delete the local export once all configured destinations have verified objects and completion
/// markers. A changed tree or unlisted local additions are refused, and so are failed resources that
/// the publication did not leave out.
async fn remove_published(
    input: &Path,
    published: &verify::Report,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), Error> {
    let left_out = published.failed_resources.len();
    let checked = tokio::select! {
        result = verify::prepare_partial(input, published.region, left_out) => result?.report,
        _ = cancelled(stop) => return Err(Error::Cancelled),
    };
    if checked.summary_sha256 != published.summary_sha256
        || checked.journal_sha256 != published.journal_sha256
    {
        return Err(Error::Verification);
    }
    tokio::fs::remove_dir_all(input)
        .await
        .map_err(|_| Error::Io)
}
