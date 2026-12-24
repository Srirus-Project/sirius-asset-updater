//! How far a run has come, for whoever watches it.

/// A run that has not read its catalog yet has no total. Only verified files count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Files from the cache or the CDN.
    pub completed: u64,
    pub total: Option<u64>,
    pub bytes: u64,
}
