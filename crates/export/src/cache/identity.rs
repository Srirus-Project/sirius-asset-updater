//! Names of cached entries: the scope, the resource and everything that the resource depends on.
use super::{fingerprint, Cache};
use crate::plan::Dependencies;
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::Error;
use std::collections::BTreeMap;

/// The identity of every resource by its path.
pub(crate) type Identities = BTreeMap<String, String>;

impl Cache {
    pub(crate) fn identities(
        &self,
        assets: &[AssetReceipt],
        dependencies: &Dependencies,
    ) -> Result<Identities, Error> {
        let hashes: BTreeMap<_, _> = assets
            .iter()
            .map(|a| (&a.relative_path, &a.stored_sha256))
            .collect();
        let mut identities = Identities::new();
        for asset in assets {
            let mut dependency_hashes = BTreeMap::new();
            for path in dependencies.get(&asset.relative_path).into_iter().flatten() {
                let hash = *hashes.get(path).ok_or(Error::Verification)?;
                dependency_hashes.insert(path.clone(), hash.clone());
            }
            let identity = self.identity(asset, &dependency_hashes)?;
            identities.insert(asset.relative_path.clone(), identity);
        }
        Ok(identities)
    }
    /// `dependencies` are the digests of the bundles that `asset` refers to, by path.
    pub(super) fn identity(
        &self,
        asset: &AssetReceipt,
        dependencies: &BTreeMap<String, String>,
    ) -> Result<String, Error> {
        fingerprint(&(
            &self.scope,
            &asset.relative_path,
            asset.provider,
            &asset.stored_sha256,
            asset.decrypted,
            dependencies,
        ))
    }
}
