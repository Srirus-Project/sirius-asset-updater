//! Which resources a run exports, which bundles each of them needs, and what the summary says about it.
mod raw_bundles;

pub(crate) use raw_bundles::RawBundles;

use crate::ExportConfig;
use sirius_asset_catalog::{AssetReceipt, Catalog, Plan, Receipt};
use sirius_asset_core::{provider::Provider, Error};
use sirius_asset_journal::{raw_bundles::Filter, summary::ExportSummary};
use std::collections::{BTreeMap, BTreeSet};

/// The other bundles that a bundle refers to, by its own path.
pub(crate) type Dependencies = BTreeMap<String, BTreeSet<String>>;

/// The first dependency of a location is the bundle that holds it, the others are what that bundle needs.
pub(crate) fn dependencies(catalog: &Catalog, plan: &Plan) -> Dependencies {
    let by_id: BTreeMap<_, _> = plan
        .assets
        .iter()
        .filter(|a| a.provider != Provider::Cri)
        .flat_map(|a| a.locations.iter().map(move |id| (*id, &a.relative_path)))
        .collect();
    let mut dependencies = Dependencies::new();
    for location in &catalog.locations {
        if let Some(owner) = location.dependencies.first().and_then(|id| by_id.get(id)) {
            let set = dependencies.entry(owner.to_string()).or_default();
            for id in &location.dependencies {
                if let Some(path) = by_id.get(id) {
                    if path != owner {
                        set.insert(path.to_string());
                    }
                }
            }
        }
    }
    dependencies
}

/// What a run exports of a download.
pub(crate) struct Selected<'a> {
    /// In the order of the receipt.
    pub(crate) assets: Vec<&'a AssetReceipt>,
    /// Those of them that are copied unchanged, alone or beside the decoded files.
    pub(crate) raw: RawBundles,
}

impl ExportConfig {
    /// The `downloaded` resources that this configuration selects. `raw` has its compiled patterns, and
    /// `dependencies` may name bundles that were not downloaded.
    pub(crate) fn selected<'a>(
        &self,
        raw: Option<&Filter>,
        downloaded: &'a [AssetReceipt],
        dependencies: &Dependencies,
    ) -> Result<Selected<'a>, Error> {
        let mut assets: Vec<_> = downloaded
            .iter()
            .filter(|a| self.selection.provider(a.provider))
            .collect();
        if !self.paths.is_empty() {
            let selected: BTreeSet<_> = self.paths.iter().collect();
            assets.retain(|a| selected.contains(&a.relative_path));
            if assets.len() != selected.len() {
                return Err(Error::AssetPath);
            }
        }
        let raw = match raw {
            Some(filter) => RawBundles::choose(filter, &assets, downloaded, dependencies)?,
            None => RawBundles::default(),
        };
        if self.raw_only() {
            assets.retain(|a| raw.contains(&a.relative_path));
        }
        if assets.is_empty() {
            return Err(Error::Selection);
        }
        Ok(Selected { assets, raw })
    }
    /// The summary of a run that has not exported anything yet. `whole_catalog` tells whether the
    /// download left nothing out.
    pub(crate) fn summary(
        &self,
        receipt: &Receipt,
        input_files: usize,
        catalog_files: usize,
        whole_catalog: bool,
    ) -> ExportSummary {
        let full_catalog = whole_catalog && input_files == catalog_files;
        ExportSummary {
            raw_bundles: self.raw_bundles.clone(),
            full_export: !self.raw_only()
                && full_catalog
                && self.selection.full()
                && self.read_kinds.is_native()
                && self.cri.full(),
            selection: self.selection.clone(),
            read_kinds: self.read_kinds.clone(),
            cri: self.cri.clone(),
            image: self.image.clone(),
            audio: self.audio.clone(),
            video: self.video,
            media_backend: self.media_backend,
            full_catalog,
            schema_version: 4,
            region: receipt.snapshot.region.unwrap_or_default(),
            platform: receipt.snapshot.platform.clone(),
            input_files,
            catalog_files,
            catalog_sha256: receipt.sha256.clone(),
            retained: self.retain_outputs,
            ..ExportSummary::default()
        }
    }
}

#[cfg(test)]
mod tests;
