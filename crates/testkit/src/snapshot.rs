//! What a Game API reports about the current resources of a region.
use chrono::{DateTime, Utc};
use serde::Serialize;

/// Bundle directory of [`Snapshot::jp`] below the CDN root.
pub const JP_BUNDLES: &str = "/asset/r1/iOS/h1";
/// Bundle directory of [`Snapshot::global`] below the CDN root.
pub const GLOBAL_BUNDLES: &str = "/asset/Android";
/// Content of the `.hash` file beside the base catalog of [`Snapshot::global`].
pub const GLOBAL_HASH: &str = "0123456789abcdef0123456789abcdef";

/// The snapshot object of the internal API, with the names and the order of its wire format.
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub region: String,
    pub schema_version: u8,
    pub environment: String,
    pub platform: String,
    pub client_version: String,
    pub protocol_version: String,
    pub master_version: Option<String>,
    pub resource_version: String,
    pub platform_hash: String,
    pub effective_cdn_root: String,
    /// Name of the environment variable with the CDN password; empty for an anonymous CDN.
    pub credential_ref: String,
    pub observed_at: DateTime<Utc>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cdn_authorization: Option<String>,
}

impl Snapshot {
    /// Schema 2, which leaves the layout to the region.
    pub fn jp(cdn_root: &str) -> Self {
        Self {
            region: "jp".into(),
            schema_version: 2,
            environment: "release".into(),
            platform: "iOS".into(),
            client_version: "1.0.4".into(),
            protocol_version: "1.0.4".into(),
            master_version: Some("m1".into()),
            resource_version: "r1".into(),
            platform_hash: "h1".into(),
            effective_cdn_root: cdn_root.into(),
            credential_ref: "PASSWORD".into(),
            observed_at: Utc::now(),
            source: "remote".into(),
            catalog_layout: None,
            catalog_url: None,
            bundle_base_url: None,
            cdn_authorization: None,
        }
    }

    /// Schema 3 for `hk`, `en` or `kr`: an explicit layout and an anonymous CDN.
    pub fn global(region: &str, cdn_root: &str) -> Self {
        let bundles = format!("{cdn_root}{GLOBAL_BUNDLES}");
        Self {
            region: region.into(),
            schema_version: 3,
            platform: "Android".into(),
            client_version: "1.0.1".into(),
            protocol_version: "1.0.3".into(),
            resource_version: "1.0.0.104".into(),
            platform_hash: GLOBAL_HASH.into(),
            credential_ref: String::new(),
            catalog_layout: Some("global".into()),
            catalog_url: Some(format!("{bundles}/catalog_1.0.0.104.bin")),
            bundle_base_url: Some(bundles),
            cdn_authorization: Some("none".into()),
            ..Self::jp(cdn_root)
        }
    }

    pub(crate) fn is_global(&self) -> bool {
        self.catalog_layout.as_deref() == Some("global")
    }
}
