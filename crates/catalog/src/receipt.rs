//! What a finished download wrote down about itself.
use crate::{
    snapshot::{CatalogLayout, Snapshot, CATALOG_LOCALES, GLOBAL_REMOTE_PLACEHOLDER},
    Selection,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{provider::Provider, Error};

#[derive(Serialize, Deserialize)]
pub struct Receipt {
    pub snapshot: Snapshot,
    pub catalog_url: String,
    pub bytes: u64,
    pub sha256: String,
    pub downloaded_at: DateTime<Utc>,
    /// Since 1.2.1. Absent in older receipts, which are JP layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_layout: Option<CatalogLayout>,
    /// Since 1.2.1: the directory remote bundle paths were resolved against. Older receipts
    /// derive it from a JP `catalog_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_base_url: Option<String>,
    /// Global: the configured localized catalog, absent for the base catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_locale: Option<String>,
    /// Global: the catalog `.hash` read before and after the download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateReceipt>,
}
#[derive(Serialize, Deserialize)]
pub struct AssetReceipt {
    pub relative_path: String,
    pub provider: Provider,
    pub bytes: u64,
    pub downloaded_sha256: String,
    pub stored_sha256: String,
    pub decrypted: bool,
}
/// A file of the plan that the CDN does not have. The run was allowed to finish without it.
#[derive(Serialize, Deserialize)]
pub struct MissingAsset {
    pub relative_path: String,
    pub provider: Provider,
    /// The last answer of the CDN.
    pub http_status: u16,
}
impl MissingAsset {
    /// The answers that can mean this. A CDN that keeps its list of files private answers 403.
    pub const HTTP_STATUS: [u16; 2] = [403, 404];
}
#[derive(Serialize, Deserialize)]
pub struct UpdateReceipt {
    #[serde(default)]
    pub selection: Selection,
    #[serde(default)]
    pub cache_hits: usize,
    pub assets: Vec<AssetReceipt>,
    pub embedded_locations: usize,
    pub logical_locations: usize,
    pub total_bytes: u64,
    /// What the plan has beside `assets`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<MissingAsset>,
}
impl Receipt {
    /// Bundle directory and optional Global placeholder for offline planning. Older receipts
    /// (JP) derive the directory from their catalog URL; newer ones must be consistent with it.
    pub fn remote(&self) -> Result<(String, Option<String>), Error> {
        let layout = self.catalog_layout.unwrap_or(CatalogLayout::Jp);
        let platform = self.snapshot.platform.as_str();
        if !matches!(platform, "iOS" | "Android") {
            return Err(Error::Verification);
        }
        match layout {
            CatalogLayout::Jp => {
                let derived = self
                    .catalog_url
                    .strip_suffix("/catalog_main.bin")
                    .ok_or(Error::Verification)?;
                if self
                    .bundle_base_url
                    .as_ref()
                    .is_some_and(|base| base != derived)
                    || self.catalog_locale.is_some()
                {
                    return Err(Error::Verification);
                }
                Ok((derived.to_owned(), None))
            }
            CatalogLayout::Global => {
                let base = self.bundle_base_url.as_ref().ok_or(Error::Verification)?;
                let expected = format!("{}/asset/{platform}", self.snapshot.effective_cdn_root);
                let stem = match &self.catalog_locale {
                    Some(locale) => format!(
                        "{base}/catalog_{}_{locale}.bin",
                        self.snapshot.resource_version
                    ),
                    None => format!("{base}/catalog_{}.bin", self.snapshot.resource_version),
                };
                if *base != expected
                    || self.catalog_url != stem
                    || self
                        .catalog_locale
                        .as_deref()
                        .is_some_and(|l| !CATALOG_LOCALES.contains(&l))
                {
                    return Err(Error::Verification);
                }
                Ok((
                    base.clone(),
                    Some(format!("{GLOBAL_REMOTE_PLACEHOLDER}/asset/{platform}")),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests;
