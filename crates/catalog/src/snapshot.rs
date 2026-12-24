//! What the Game API reports about the published version.
mod target;
mod version;

pub use target::{CatalogTarget, CdnAccess, Expected};
pub use version::VersionPolicy;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{region::Region, Error};

/// Localized Global catalog suffixes (the client's `LocaleManager` codes; Japanese is the base).
pub const CATALOG_LOCALES: &[&str] = &["en", "zh-Hant", "zh-Hans", "ko"];
/// The only absolute remote-bundle host a Global catalog may name. The client replaces it with
/// its CDN root; any other absolute URL is rejected.
pub(crate) const GLOBAL_REMOTE_PLACEHOLDER: &str = "https://dummy.net";
/// CDN authorization for one configured root.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CdnAuthorization {
    /// HTTP Basic with `username_env`/`credential_env` (required for JP).
    #[default]
    Basic,
    /// No Authorization header; accepted only for HK/EN/KR roots without credential references.
    None,
}
/// How a client family lays out catalogs and bundles on its CDN.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CatalogLayout {
    /// `{root}/asset/{version}/{platform}/{hash}/catalog_main.bin`, bundles beside it.
    Jp,
    /// `{root}/asset/{platform}/catalog_{version}[_{locale}].bin` with a sibling `.hash`;
    /// bundles in `{root}/asset/{platform}`.
    Global,
}
impl CatalogLayout {
    fn for_region(region: Region) -> Self {
        if region.family() == "global" {
            Self::Global
        } else {
            Self::Jp
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Region>,
    pub schema_version: u8,
    pub environment: String,
    pub platform: String,
    pub client_version: String,
    pub protocol_version: String,
    pub master_version: Option<String>,
    pub resource_version: String,
    pub platform_hash: String,
    pub effective_cdn_root: String,
    pub credential_ref: String,
    pub observed_at: DateTime<Utc>,
    pub source: String,
    /// Schema 3 only (all four fields): explicit layout, base catalog URL, bundle directory
    /// and CDN authorization. They must equal what the layout derives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_layout: Option<CatalogLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdn_authorization: Option<CdnAuthorization>,
}
/// The versions that tell one published state of a region from another.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Versions {
    pub resource_version: String,
    pub client_version: String,
    pub protocol_version: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotResponse {
    pub snapshot: Snapshot,
    pub stale: bool,
}
impl Snapshot {
    pub fn versions(&self) -> Versions {
        Versions {
            resource_version: self.resource_version.clone(),
            client_version: self.client_version.clone(),
            protocol_version: self.protocol_version.clone(),
        }
    }
    pub fn region_identity(&self) -> Result<Region, Error> {
        match (self.schema_version, self.region) {
            (1, None) if self.platform == "iOS" && self.protocol_version == "1.0.3" => {
                Ok(Region::Jp)
            }
            (2, Some(region))
                if region != Region::Cn
                    && self.catalog_layout.is_none()
                    && matches!(self.platform.as_str(), "iOS" | "Android") =>
            {
                Ok(region)
            }
            (3, Some(region))
                if region != Region::Cn
                    && self.catalog_layout == Some(CatalogLayout::for_region(region))
                    && matches!(self.platform.as_str(), "iOS" | "Android") =>
            {
                Ok(region)
            }
            _ => Err(Error::Verification),
        }
    }
}

#[cfg(test)]
mod tests;
