//! Which bundles a run copies unchanged: those that the patterns select and, on request, all that these need.
use super::Dependencies;
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::{provider::Provider, Error};
use sirius_asset_journal::raw_bundles::{Filter, Reason};
use std::collections::{BTreeMap, BTreeSet};

/// These bundles by path, with what their records say about it. They are known before the first resource, so
/// no worker matches patterns.
#[derive(Default)]
pub(crate) struct RawBundles(BTreeMap<String, Option<Reason>>);

impl RawBundles {
    /// `exported` are the resources of the run: a part of the `downloaded` ones, and those that the CDN did
    /// not have. A dependency among the latter stops nobody, because it is a failed resource of the run.
    pub(super) fn choose(
        filter: &Filter,
        exported: &[(Provider, &str)],
        downloaded: &[AssetReceipt],
        dependencies: &Dependencies,
    ) -> Result<Self, Error> {
        let selected = exported
            .iter()
            .filter(|(provider, path)| filter.matches(*provider, path))
            .map(|(_, path)| *path);
        let mut chosen: BTreeMap<&str, _> = selected
            .map(|path| (path, filter.recorded(Reason::Selected)))
            .collect();
        if filter.config().include_dependencies {
            let exported: BTreeSet<&str> = exported.iter().map(|(_, path)| *path).collect();
            let mut pending: Vec<&str> = chosen.keys().copied().collect();
            while let Some(bundle) = pending.pop() {
                for dependency in dependencies.get(bundle).into_iter().flatten() {
                    if chosen.contains_key(dependency.as_str()) {
                        continue;
                    }
                    if !exported.contains(dependency.as_str()) {
                        return Err(Error::MissingDependency {
                            bundle: bundle.into(),
                            dependency: dependency.clone(),
                            downloaded: downloaded.iter().any(|a| a.relative_path == *dependency),
                        });
                    }
                    chosen.insert(dependency, filter.recorded(Reason::Dependency));
                    pending.push(dependency);
                }
            }
        }
        let owned = chosen
            .into_iter()
            .map(|(path, reason)| (path.to_owned(), reason));
        Ok(Self(owned.collect()))
    }
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    /// What the record of this bundle says about its copy.
    pub(crate) fn reason(&self, path: &str) -> Option<Reason> {
        self.0.get(path).copied().flatten()
    }
}
