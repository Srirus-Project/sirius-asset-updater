//! The order in which the resources of an export claim their keys.
use crate::names::without_hash;
use sirius_asset_journal::report::ResourceReport;

/// Resources sorted by location without the content hash, then by the whole source path. A journal
/// has them in the order in which the workers finished, which differs between two equal exports.
/// Without the hash a new version of one bundle does not change who holds a contested key.
pub(super) fn claim_order(resources: &[ResourceReport]) -> Vec<&ResourceReport> {
    let mut ordered: Vec<_> = resources.iter().collect();
    ordered.sort_by_key(|resource| (location(&resource.source), &resource.source));
    ordered
}

/// `dir/name_<32 hex>.bundle` -> `dir/name`, the same for every version of a resource.
pub(super) fn location(source: &str) -> &str {
    without_hash(source.strip_suffix(".bundle").unwrap_or(source))
}
