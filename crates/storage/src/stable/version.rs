//! `_sirius/version.json`: the publication that last completed.
use super::{manifest::Reference, publish::Context};
use crate::{
    destination::Destination,
    runtime::{Publisher, ReleaseInfo},
    target::StableCounts,
};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_journal::verify;
use tokio::sync::watch;

pub(super) const PATH: &str = "_sirius/version.json";

#[derive(Serialize)]
struct StableVersion<'a> {
    schema_version: u8,
    layout: &'static str,
    region: Region,
    publication_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    release: Option<&'a ReleaseInfo>,
    /// The manifest of this publication. One that differs belongs to the next publication.
    manifest: &'a Reference,
    files: usize,
    bytes: u64,
    uploaded: usize,
    unchanged: usize,
    /// The keys to delete once this file is written.
    pruned: usize,
    deduplicated: usize,
    renamed: usize,
    /// Partial publication only; the sources are in `verification.failed_resources`.
    #[serde(skip_serializing_if = "is_zero")]
    failed_resources: usize,
    #[serde(skip_serializing_if = "is_zero")]
    carried_forward: usize,
    completed_at: String,
    verification: &'a verify::Report,
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The part of an earlier file that says whose tree it is.
#[derive(Deserialize)]
struct Owner {
    region: Region,
}
impl Publisher<'_> {
    /// Refuses a tree that was published for another region, whatever its prefix is called. A tree without
    /// a completed publication belongs to nobody. A file that names no region may be anybody's.
    pub(crate) async fn check_owner(
        &self,
        destination: &Destination,
        region: Region,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let version = match self.read_state(destination, PATH, stop).await {
            Ok(Some(version)) => version,
            Ok(None) => return Ok(()),
            Err(Error::Size) => return Err(Error::TargetRegion),
            Err(error) => return Err(error),
        };
        match sonic_rs::from_slice(&version) {
            Ok(Owner { region: owner }) if owner == region => Ok(()),
            _ => Err(Error::TargetRegion),
        }
    }
}

/// `bytes` is the total size of the files in the manifest.
pub(super) fn encode(
    context: &Context<'_>,
    release: Option<&ReleaseInfo>,
    manifest: &Reference,
    counts: &StableCounts,
    bytes: u64,
) -> Result<Vec<u8>, Error> {
    let version = StableVersion {
        schema_version: 1,
        layout: "stable",
        region: context.region,
        publication_id: context.id,
        release,
        manifest,
        files: counts.files + counts.carried_forward,
        bytes,
        uploaded: counts.uploaded,
        unchanged: counts.unchanged,
        pruned: counts.pruned,
        deduplicated: counts.deduplicated,
        renamed: counts.renamed,
        failed_resources: counts.failed_resources,
        carried_forward: counts.carried_forward,
        completed_at: chrono::Utc::now().to_rfc3339(),
        verification: context.report,
    };
    sonic_rs::to_vec_pretty(&version).map_err(|_| Error::Verification)
}
