//! How far a run has come, for whoever watches it.
use sirius_asset_catalog::Versions;

/// A run that has not read its catalog yet has no total. Only verified files count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// What the run downloads. It is there as soon as a snapshot has passed all checks and stays the same
    /// to the end of the run.
    pub versions: Option<Versions>,
    /// Files from the cache or the CDN.
    pub completed: u64,
    /// Files that the CDN does not have. This is known at the end of a run.
    pub missing: u64,
    pub total: Option<u64>,
    pub bytes: u64,
}
