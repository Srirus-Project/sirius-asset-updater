//! The remote files behind a catalog, by provider and with safe paths.
use crate::Catalog;
use serde::Serialize;
use sirius_asset_core::{provider::Provider, Error};
use sirius_asset_files::path::is_bundle_path;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Asset {
    pub relative_path: String,
    pub provider: Provider,
    pub locations: Vec<u32>,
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
            let provider = match location.provider_id.as_str() {
                "Fwk.Crypt.AssetBundleCryptProvider" => Provider::EncryptedBundle,
                "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleProvider" => {
                    Provider::UnityBundle
                }
                "CriWare.Assets.CriResourceProvider" => Provider::Cri,
                "UnityEngine.ResourceManagement.ResourceProviders.BundledAssetProvider" => {
                    logical_locations += 1;
                    continue;
                }
                _ => return Err(Error::Provider),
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
            if let Some(existing) = assets.get_mut(path) {
                if existing.provider != provider {
                    return Err(Error::Provider);
                }
                existing.locations.push(location.id);
            } else {
                assets.insert(
                    path.to_owned(),
                    Asset {
                        relative_path: path.to_owned(),
                        provider,
                        locations: vec![location.id],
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
