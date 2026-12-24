//! The remote files behind a catalog, by provider and with safe paths.
use crate::{Catalog, Content};
use serde::Serialize;
use sirius_asset_core::{provider::Provider, Error};
use sirius_asset_files::path::is_bundle_path;
use std::collections::BTreeMap;

/// Loads an asset out of the bundles its location depends on.
const ASSET_PROVIDER: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.BundledAssetProvider";

#[derive(Debug, Serialize)]
pub struct Asset {
    pub relative_path: String,
    pub provider: Provider,
    pub locations: Vec<u32>,
    /// What the catalog says about the file, if that identifies its content.
    #[serde(skip)]
    pub content: Option<Content>,
}
#[derive(Debug, Serialize)]
pub struct Plan {
    pub assets: Vec<Asset>,
    pub embedded_locations: usize,
    pub logical_locations: usize,
}
impl Catalog {
    pub fn plan(&self, remote_dir: &str) -> Result<Plan, Error> {
        self.plan_with(remote_dir, None)
    }
    /// `placeholder` is the exact absolute bundle directory a Global catalog names
    /// (`https://dummy.net/asset/{platform}`); the client substitutes its CDN root, so ids under
    /// it resolve against `remote_dir`. Every other absolute URL is rejected.
    pub fn plan_with(&self, remote_dir: &str, placeholder: Option<&str>) -> Result<Plan, Error> {
        let mut assets = BTreeMap::<String, Asset>::new();
        let mut embedded_locations = 0;
        let mut logical_locations = 0;
        let prefix = format!("{remote_dir}/");
        let placeholder = placeholder.map(|p| format!("{p}/"));
        for location in &self.locations {
            let Some(provider) = location.file_provider() else {
                if location.provider_id != ASSET_PROVIDER {
                    return Err(Error::Provider);
                }
                logical_locations += 1;
                continue;
            };
            let id = &location.internal_id;
            let path = if let Some(relative) = id.strip_prefix("{Fwk.Resource.RemoteAssetDir}/") {
                relative
            } else if let Some(relative) = id.strip_prefix(&prefix) {
                relative
            } else if let Some(relative) = placeholder
                .as_deref()
                .and_then(|placeholder| id.strip_prefix(placeholder))
            {
                relative
            } else if let Some(relative) =
                id.strip_prefix("{UnityEngine.AddressableAssets.Addressables.RuntimePath}/")
            {
                if !is_bundle_path(relative) {
                    return Err(Error::AssetPath);
                }
                embedded_locations += 1;
                continue;
            } else {
                return Err(Error::AssetPath);
            };
            if !is_bundle_path(path) {
                return Err(Error::AssetPath);
            }
            let content = location.content.filter(|content| content.identifies(path));
            if let Some(existing) = assets.get_mut(path) {
                if existing.provider != provider {
                    return Err(Error::Provider);
                }
                // Rows that do not agree about a file identify nothing.
                if existing.content != content {
                    existing.content = None;
                }
                existing.locations.push(location.id);
            } else {
                assets.insert(
                    path.to_owned(),
                    Asset {
                        relative_path: path.to_owned(),
                        provider,
                        locations: vec![location.id],
                        content,
                    },
                );
            }
        }
        // Remain safe on case-insensitive deployment filesystems as well as Linux.
        let folded: std::collections::BTreeSet<_> = assets
            .keys()
            .map(|path| path.to_ascii_lowercase())
            .collect();
        if folded.len() != assets.len() {
            return Err(Error::AssetPath);
        }
        for path in &folded {
            for (i, _) in path.match_indices('/') {
                if folded.contains(&path[..i]) {
                    return Err(Error::AssetPath);
                }
            }
        }
        Ok(Plan {
            assets: assets.into_values().collect(),
            embedded_locations,
            logical_locations,
        })
    }
}

#[cfg(test)]
mod tests;
