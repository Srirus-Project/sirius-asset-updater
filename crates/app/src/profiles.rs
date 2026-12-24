//! Named pipelines a client may start: which documents they use and for which region.
use serde::Deserialize;
use sirius_asset_core::region::Region;
use sirius_asset_jobs::{Operation, Request};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub region: Region,
    pub download_config: Option<PathBuf>,
    pub export_config: Option<PathBuf>,
    pub storage_config: Option<PathBuf>,
    /// Configured source for standalone verify/export. Update uses its own publication.
    pub input: Option<PathBuf>,
}
impl Profile {
    fn supports(&self, op: Operation) -> bool {
        match op {
            Operation::Update => self.download_config.is_some(),
            Operation::Export => self.input.is_some() && self.export_config.is_some(),
            Operation::Verify => self.input.is_some(),
        }
    }
}
/// The profile that may run `request`.
pub(crate) fn select<'a>(
    profiles: &'a BTreeMap<String, Profile>,
    request: &Request,
) -> Option<&'a Profile> {
    profiles
        .get(&request.profile)
        .filter(|p| p.region == request.region && p.supports(request.operation))
}
