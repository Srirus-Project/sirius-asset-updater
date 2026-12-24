//! Names of cached entries: the scope, the resource and everything that the resource depends on.
use super::{fingerprint, Cache};
use crate::plan::{Dependencies, RawBundles};
use sirius_asset_catalog::{AssetReceipt, MissingAsset};
use sirius_asset_core::Error;
use std::collections::BTreeMap;

/// Stands for the digest of a dependency that the CDN did not have, and equals none. A bundle that was decoded
/// without it is decoded again as soon as the file is there.
const MISSING: &str = "missing";

/// The identity of every resource by its path.
pub(crate) type Identities = BTreeMap<String, String>;

impl Cache {
    pub(crate) fn identities(
        &self,
        assets: &[AssetReceipt],
        missing: &[MissingAsset],
        dependencies: &Dependencies,
        raw: &RawBundles,
    ) -> Result<Identities, Error> {
        let there = assets.iter().map(|a| (&a.relative_path, &*a.stored_sha256));
        let missing = missing.iter().map(|a| (&a.relative_path, MISSING));
        let hashes: BTreeMap<_, _> = there.chain(missing).collect();
        let mut identities = Identities::new();
        for asset in assets {
            let mut dependency_hashes = BTreeMap::new();
            for path in dependencies.get(&asset.relative_path).into_iter().flatten() {
                let hash = *hashes.get(path).ok_or(Error::Verification)?;
                dependency_hashes.insert(path.clone(), hash.to_owned());
            }
            let mut identity = self.identity(asset, &dependency_hashes)?;
            // With such a reason other bundles decide whether this one is copied, so the scope and its own
            // content do not tell what an entry has to contain.
            if let Some(reason) = raw.reason(&asset.relative_path) {
                identity = fingerprint(&(identity, reason))?;
            }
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
