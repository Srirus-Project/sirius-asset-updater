//! Checks a snapshot against the local configuration and derives every address of the download.
use super::{
    CatalogLayout, CdnAuthorization, SnapshotResponse, VersionPolicy, GLOBAL_REMOTE_PLACEHOLDER,
};
use chrono::{DateTime, Utc};
use sirius_asset_core::{
    region::{Platform, Region},
    Error,
};
use sirius_asset_files::path::is_release_name;
use std::collections::BTreeMap;

/// What a snapshot must agree with. All of it comes from the local configuration.
#[derive(Clone, Debug)]
pub struct Expected<'a> {
    pub region: Region,
    pub platform: Platform,
    pub environment: &'a str,
    pub client_version: &'a str,
    pub protocol_version: &'a str,
    /// Applies to the client and the protocol version, and to nothing else.
    pub version_policy: VersionPolicy,
    pub cdn_roots: BTreeMap<&'a str, CdnAccess<'a>>,
    /// Global only: the localized catalog to download instead of the base catalog.
    pub locale: Option<&'a str>,
}
/// How one configured CDN root may be used.
#[derive(Clone, Copy, Debug)]
pub struct CdnAccess<'a> {
    pub authorization: CdnAuthorization,
    /// Name of the credential the snapshot must refer to; empty for an anonymous root.
    pub credential_ref: &'a str,
}
/// Everything a download needs from a validated snapshot. URLs are derived from the layout,
/// never from string surgery on another URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogTarget {
    pub layout: CatalogLayout,
    pub catalog_url: String,
    /// Global: the catalog's `.hash` URL, read before and after the download.
    pub hash_url: Option<String>,
    pub bundle_base_url: String,
    /// Global: `https://dummy.net/asset/{platform}`, mapped onto `bundle_base_url`.
    pub remote_placeholder: Option<String>,
    pub authorization: CdnAuthorization,
}
impl SnapshotResponse {
    pub fn catalog_url(&self, expected: &Expected, now: DateTime<Utc>) -> Result<String, Error> {
        Ok(self.target(expected, now)?.catalog_url)
    }
    /// Validates identity, freshness, layout and credential scope before any CDN request.
    pub fn target(&self, expected: &Expected, now: DateTime<Utc>) -> Result<CatalogTarget, Error> {
        let s = &self.snapshot;
        if !self.is_current(now) || !self.has_identity(expected) {
            return Err(Error::Snapshot);
        }
        let layout = s.catalog_layout.unwrap_or(CatalogLayout::Jp);
        let authorization = s.cdn_authorization.unwrap_or_default();
        if layout != CatalogLayout::for_region(expected.region)
            || (layout == CatalogLayout::Global && !lower_hex32(&s.platform_hash))
            || (layout == CatalogLayout::Jp && expected.locale.is_some())
        {
            return Err(Error::Snapshot);
        }
        // A remote reference may not select an arbitrary local environment variable, and the
        // snapshot cannot turn a Basic root anonymous (or the reverse).
        let access = expected
            .cdn_roots
            .get(s.effective_cdn_root.as_str())
            .ok_or(Error::Snapshot)?;
        if authorization != access.authorization || s.credential_ref != access.credential_ref {
            return Err(Error::Snapshot);
        }
        let (base_catalog, target) = self.addresses(layout, authorization, expected);
        if s.catalog_url
            .as_ref()
            .is_some_and(|url| *url != base_catalog)
            || s.bundle_base_url
                .as_ref()
                .is_some_and(|url| *url != target.bundle_base_url)
        {
            return Err(Error::Snapshot);
        }
        Ok(target)
    }
    fn is_current(&self, now: DateTime<Utc>) -> bool {
        let age = now
            .signed_duration_since(self.snapshot.observed_at)
            .num_milliseconds();
        !self.stale && (0..=300_000).contains(&age)
    }
    fn has_identity(&self, expected: &Expected) -> bool {
        let s = &self.snapshot;
        let schema = match s.schema_version {
            1 => {
                s.region.is_none()
                    && expected.region == Region::Jp
                    && expected.platform == Platform::Ios
                    && s.protocol_version == "1.0.3"
            }
            2 | 3 => s.region == Some(expected.region),
            _ => false,
        };
        // Schema 3 states the layout explicitly; earlier schemas never carry it.
        let explicit = [
            s.catalog_layout.is_some(),
            s.catalog_url.is_some(),
            s.bundle_base_url.is_some(),
            s.cdn_authorization.is_some(),
        ];
        schema
            && explicit
                .iter()
                .all(|present| *present == (s.schema_version == 3))
            && s.environment == expected.environment
            && s.platform == expected.platform.name()
            && expected
                .version_policy
                .accepts(expected.client_version, &s.client_version)
            && expected
                .version_policy
                .accepts(expected.protocol_version, &s.protocol_version)
            && s.source == "remote"
            && is_release_name(&s.resource_version)
            && is_release_name(&s.platform_hash)
    }
    /// The base catalog, which schema 3 repeats, and the target with the configured locale.
    fn addresses(
        &self,
        layout: CatalogLayout,
        authorization: CdnAuthorization,
        expected: &Expected,
    ) -> (String, CatalogTarget) {
        let s = &self.snapshot;
        let root = &s.effective_cdn_root;
        let version = &s.resource_version;
        let platform = expected.platform.name();
        match layout {
            CatalogLayout::Jp => {
                let base = format!("{root}/asset/{version}/{platform}/{}", s.platform_hash);
                let catalog = format!("{base}/catalog_main.bin");
                (
                    catalog.clone(),
                    CatalogTarget {
                        layout,
                        catalog_url: catalog,
                        hash_url: None,
                        bundle_base_url: base,
                        remote_placeholder: None,
                        authorization,
                    },
                )
            }
            CatalogLayout::Global => {
                let base = format!("{root}/asset/{platform}");
                let stem = match expected.locale {
                    Some(locale) => format!("{base}/catalog_{version}_{locale}"),
                    None => format!("{base}/catalog_{version}"),
                };
                (
                    format!("{base}/catalog_{version}.bin"),
                    CatalogTarget {
                        layout,
                        catalog_url: format!("{stem}.bin"),
                        hash_url: Some(format!("{stem}.hash")),
                        bundle_base_url: base,
                        remote_placeholder: Some(format!(
                            "{GLOBAL_REMOTE_PLACEHOLDER}/asset/{platform}"
                        )),
                        authorization,
                    },
                )
            }
        }
    }
}
fn lower_hex32(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
