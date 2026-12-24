//! Offline receipt verification; never follows asset symlinks or contacts a server.
use crate::{directory, Catalog, MissingAsset, Receipt};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{provider::Provider, region::Region, stored::is_zero, Error};
use sirius_asset_files::{
    digest::{self, Digested, Expect},
    path::is_bundle_path,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tokio::io::AsyncReadExt;

/// The receipt or the catalog.
const MAX_DOCUMENT: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Verification {
    pub full_catalog: bool,
    pub catalog_remote_files: usize,
    pub catalog_verified: bool,
    pub region: Region,
    pub platform: String,
    pub environment: String,
    pub resource_version: String,
    pub platform_hash: String,
    pub catalog_sha256: String,
    pub asset_files_verified: usize,
    /// Files that the CDN did not have, as the receipt says. With the verified ones they are the plan.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub asset_files_missing: usize,
    pub asset_bytes_verified: u64,
    pub planned_remote_files: usize,
    pub embedded_locations: usize,
    pub decrypted_bundles: usize,
}
async fn file(root: &Path, relative: &str) -> Result<PathBuf, Error> {
    if !is_bundle_path(relative) {
        return Err(Error::Verification);
    }
    let mut path = root.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let meta = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|_| Error::Verification)?;
        if if parts.peek().is_some() {
            !meta.is_dir()
        } else {
            !meta.is_file()
        } {
            return Err(Error::Verification);
        }
    }
    Ok(path)
}
async fn bounded(path: &Path, max: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await
        .map_err(|_| Error::Verification)?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| Error::Verification)?;
    if bytes.len() > max {
        return Err(Error::Verification);
    }
    Ok(bytes)
}
async fn hash(path: &Path, bytes: u64) -> Result<Digested, Error> {
    digest::file(path, Expect::Size(bytes))
        .await
        .map_err(|_| Error::Verification)
}
/// A download that is what its receipt and its catalog say, with these two as they were checked.
pub struct Verified {
    pub report: Verification,
    pub receipt: Receipt,
    pub catalog: Catalog,
}
pub async fn verify(download: &Path) -> Result<Verification, Error> {
    Ok(read(download).await?.report)
}
/// The same, and returns what it has read.
pub async fn read(download: &Path) -> Result<Verified, Error> {
    let root = tokio::fs::canonicalize(download)
        .await
        .map_err(|_| Error::Verification)?;
    let receipt: Receipt = sonic_rs::from_slice(
        &bounded(&file(&root, directory::RECEIPT).await?, MAX_DOCUMENT).await?,
    )
    .map_err(|_| Error::Verification)?;
    let region = receipt.snapshot.region_identity()?;
    let bytes = bounded(&file(&root, directory::CATALOG).await?, MAX_DOCUMENT).await?;
    if bytes.len() as u64 != receipt.bytes || digest::sha256(&bytes) != receipt.sha256 {
        return Err(Error::Verification);
    }
    let catalog = Catalog::parse(&bytes)?;
    let (remote, placeholder) = receipt.remote()?;
    let full_plan = catalog.plan_with(&remote, placeholder.as_deref())?;
    let selection = receipt
        .update
        .as_ref()
        .map(|u| u.selection.clone())
        .unwrap_or_default();
    let selected = catalog.select(&selection)?;
    let plan = selected.plan_with(&remote, placeholder.as_deref())?;
    let mut result = Verification {
        full_catalog: receipt.update.is_some()
            && selected.locations.len() == catalog.locations.len(),
        catalog_remote_files: full_plan.assets.len(),
        catalog_verified: true,
        region,
        platform: receipt.snapshot.platform.clone(),
        environment: receipt.snapshot.environment.clone(),
        resource_version: receipt.snapshot.resource_version.clone(),
        platform_hash: receipt.snapshot.platform_hash.clone(),
        catalog_sha256: receipt.sha256.clone(),
        asset_files_verified: 0,
        asset_files_missing: 0,
        asset_bytes_verified: 0,
        planned_remote_files: plan.assets.len(),
        embedded_locations: plan.embedded_locations,
        decrypted_bundles: 0,
    };
    if let Some(update) = &receipt.update {
        // Every file of the plan is there or missing. The two loops below take each of them out once.
        if update.assets.len().checked_add(update.missing.len()) != Some(plan.assets.len())
            || update.embedded_locations != plan.embedded_locations
            || update.logical_locations != plan.logical_locations
        {
            return Err(Error::Verification);
        }
        // The serialized graph must still be exactly the graph decoded from this catalog.
        let graph = sonic_rs::to_vec(&catalog).map_err(|_| Error::Verification)?;
        let actual = hash(
            &file(&root, directory::LOCATIONS).await?,
            graph.len() as u64,
        )
        .await?;
        if actual.sha256 != digest::sha256(&graph) {
            return Err(Error::Verification);
        }
        let mut expected: BTreeMap<_, _> = plan
            .assets
            .into_iter()
            .map(|a| (a.relative_path, a.provider))
            .collect();
        for asset in &update.assets {
            if expected.remove(&asset.relative_path) != Some(asset.provider)
                || asset.bytes == 0
                || asset.bytes > 2 * 1024 * 1024 * 1024
                || (asset.decrypted && asset.provider != Provider::EncryptedBundle)
                || (!asset.decrypted && asset.stored_sha256 != asset.downloaded_sha256)
            {
                return Err(Error::Verification);
            }
            let path = file(
                &root,
                &format!("{}/{}", directory::ASSETS, asset.relative_path),
            )
            .await?;
            let actual = hash(&path, asset.bytes).await?;
            if actual.sha256 != asset.stored_sha256
                || ((asset.decrypted || asset.provider == Provider::UnityBundle)
                    && actual.prefix != b"UnityFS\0")
            {
                return Err(Error::Verification);
            }
            result.asset_bytes_verified = result
                .asset_bytes_verified
                .checked_add(asset.bytes)
                .ok_or(Error::Verification)?;
            if result.asset_bytes_verified > 128 * 1024 * 1024 * 1024 {
                return Err(Error::Verification);
            }
            result.asset_files_verified += 1;
            result.decrypted_bundles += usize::from(asset.decrypted);
        }
        for asset in &update.missing {
            if expected.remove(&asset.relative_path) != Some(asset.provider)
                || !MissingAsset::HTTP_STATUS.contains(&asset.http_status)
            {
                return Err(Error::Verification);
            }
            result.asset_files_missing += 1;
        }
        if result.asset_bytes_verified != update.total_bytes {
            return Err(Error::Verification);
        }
    }
    Ok(Verified {
        report: result,
        receipt,
        catalog,
    })
}

#[cfg(test)]
mod tests;
