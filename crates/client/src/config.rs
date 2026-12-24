//! The download configuration document.
mod assets;

pub use assets::{AssetConfig, DecryptConfig};

use crate::network::Network;
use reqwest::Url;
use serde::Deserialize;
use sirius_asset_catalog::{CdnAccess, CdnAuthorization, Expected, VersionPolicy, CATALOG_LOCALES};
use sirius_asset_core::{
    region::{Platform, Region},
    Error,
};
use sirius_asset_files::path::is_release_name;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub logging: Option<sirius_asset_logging::Config>,
    #[serde(default)]
    pub region: Region,
    #[serde(default)]
    pub platform: Option<Platform>,
    #[serde(default)]
    pub protocol_version: Option<String>,
    pub game_api_root: String,
    #[serde(default)]
    pub network: Network,
    /// Use /api/v1/{region} and /internal/v1/{region} on a multi-region proxy.
    #[serde(default)]
    pub regional_routes: bool,
    pub internal_token_env: String,
    #[serde(default)]
    pub refresh_token_env: Option<String>,
    pub environment: String,
    pub client_version: String,
    /// `at_least` also accepts snapshots with a newer client or protocol version.
    #[serde(default)]
    pub version_policy: VersionPolicy,
    pub output: PathBuf,
    pub cdn_roots: BTreeMap<String, CdnAuth>,
    #[serde(default)]
    pub assets: Option<AssetConfig>,
    /// Global only: download the localized catalog `catalog_{version}_{locale}.bin` instead of
    /// the base (Japanese) catalog. One of [`CATALOG_LOCALES`]; omitted selects the base catalog.
    #[serde(default)]
    pub catalog_locale: Option<String>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CdnAuth {
    #[serde(default)]
    pub authorization: CdnAuthorization,
    /// Required for `basic`; must be omitted for `none`.
    #[serde(default)]
    pub username_env: String,
    /// Required for `basic`; must be omitted for `none`.
    #[serde(default)]
    pub credential_env: String,
}
impl CdnAuth {
    fn access(&self) -> CdnAccess<'_> {
        CdnAccess {
            authorization: self.authorization,
            credential_ref: match self.authorization {
                CdnAuthorization::Basic => &self.credential_env,
                CdnAuthorization::None => "",
            },
        }
    }
}
impl Config {
    pub(crate) fn api_url(&self, internal: bool, suffix: &str) -> String {
        let scope = if internal { "internal" } else { "api" };
        if self.regional_routes {
            format!(
                "{}/{scope}/v1/{}/{suffix}",
                self.game_api_root,
                self.region.name()
            )
        } else {
            format!("{}/{scope}/v1/{suffix}", self.game_api_root)
        }
    }
    pub fn platform(&self) -> Platform {
        self.platform.unwrap_or(self.region.default_platform())
    }
    pub fn protocol_version(&self) -> &str {
        self.protocol_version
            .as_deref()
            .unwrap_or(self.region.protocol_version())
    }
    /// The names of all variables that a download reads: tokens, credentials, the key of the bundles and
    /// proxies.
    pub fn secret_env_names(&self) -> BTreeSet<&str> {
        let mut names = BTreeSet::from([self.internal_token_env.as_str()]);
        names.extend(self.refresh_token_env.as_deref());
        // Anonymous (`none`) roots have no secrets.
        for auth in self.cdn_roots.values() {
            if auth.authorization == CdnAuthorization::Basic {
                names.extend([&*auth.username_env, &*auth.credential_env]);
            }
        }
        if let Some(decrypt) = self.assets.as_ref().and_then(|c| c.decrypt.as_ref()) {
            names.extend([&*decrypt.key_hex_env, &*decrypt.nonce_seed_hex_env]);
        }
        let proxies = [&self.network.api_proxy, &self.network.cdn_proxy];
        for proxy in proxies.into_iter().flatten() {
            names.insert(&proxy.url_env);
            names.extend(proxy.authorization_env.as_deref());
        }
        names
    }
    /// What a snapshot must agree with before anything is downloaded.
    pub(crate) fn expected(&self) -> Expected<'_> {
        Expected {
            region: self.region,
            platform: self.platform(),
            environment: &self.environment,
            client_version: &self.client_version,
            protocol_version: self.protocol_version(),
            version_policy: self.version_policy,
            cdn_roots: self
                .cdn_roots
                .iter()
                .map(|(root, auth)| (root.as_str(), auth.access()))
                .collect(),
            locale: self.catalog_locale.as_deref(),
        }
    }
    pub fn validate(&self) -> Result<(), Error> {
        if let Some(log) = &self.logging {
            log.validate().map_err(|_| Error::Config)?;
        }
        self.network.validate()?;
        if self.region == Region::Cn {
            return Err(Error::ReservedRegion);
        }
        for value in self.cdn_roots.keys() {
            if let Ok(url) = Url::parse(value) {
                if !self
                    .region
                    .matches_known_service(url.host_str().unwrap_or(""), url.path())
                {
                    return Err(Error::Config);
                }
            }
        }
        if let Some(assets) = &self.assets {
            assets.validate()?;
        }
        let global = self.region.family() == "global";
        if self
            .catalog_locale
            .as_deref()
            .is_some_and(|locale| !global || !CATALOG_LOCALES.contains(&locale))
        {
            return Err(Error::Config);
        }
        for auth in self.cdn_roots.values() {
            let valid = match auth.authorization {
                CdnAuthorization::Basic => {
                    !auth.username_env.is_empty() && !auth.credential_env.is_empty()
                }
                // JP CDNs require Basic; anonymous access is verified only for Global.
                CdnAuthorization::None => {
                    global && auth.username_env.is_empty() && auth.credential_env.is_empty()
                }
            };
            if !valid {
                return Err(Error::Config);
            }
        }
        if !is_api_root(&self.game_api_root)
            || !is_release_name(&self.environment)
            || !is_release_name(&self.client_version)
            || !is_release_name(self.protocol_version())
            || !self.version_policy.supports(&self.client_version)
            || !self.version_policy.supports(self.protocol_version())
            || self.output.as_os_str().is_empty()
            || self.cdn_roots.is_empty()
            || self.cdn_roots.keys().any(|s| !is_cdn_root(s))
        {
            return Err(Error::Config);
        }
        Ok(())
    }
}
/// Origin of the Game API: HTTPS, or plain HTTP to one of the two usual addresses of this machine. Receivers
/// of completions and storage may have any loopback address.
fn is_api_root(s: &str) -> bool {
    Url::parse(s).is_ok_and(|u| {
        u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.path() == "/"
            && u.query().is_none()
            && u.fragment().is_none()
            && !s.ends_with('/')
            && (u.scheme() == "https"
                || (u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "[::1]"))))
    })
}
/// HTTPS origin of a CDN with an optional plain path prefix.
pub(crate) fn is_cdn_root(s: &str) -> bool {
    Url::parse(s).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && !s.ends_with('/')
            && !s.contains('%')
            && !s.contains('\\')
            && !s.split('/').any(|p| matches!(p, "." | ".."))
            && u.path().split('/').all(|p| {
                p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            })
    })
}
