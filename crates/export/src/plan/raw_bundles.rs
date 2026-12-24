//! Which bundles a run copies unchanged.
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_journal::raw_bundles::Filter;
use std::collections::BTreeSet;

/// The paths of these bundles. They are known before the first resource, so no worker matches patterns.
#[derive(Default)]
pub(crate) struct RawBundles(BTreeSet<String>);

impl RawBundles {
    /// `exported` are the resources of the run.
    pub(super) fn choose(filter: &Filter, exported: &[&AssetReceipt]) -> Self {
        let copied = exported
            .iter()
            .filter(|a| filter.matches(a.provider, &a.relative_path));
        Self(copied.map(|a| a.relative_path.clone()).collect())
    }
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.0.contains(path)
    }
}
