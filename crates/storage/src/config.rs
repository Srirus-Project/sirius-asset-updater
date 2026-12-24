//! Storage configuration and its validation; nothing here touches storage.
use super::{
    backend::{Backend, PublicReadPolicy},
    template::region_template,
};
use serde::Deserialize;
use sirius_asset_core::{region::Region, Error};
use sirius_asset_files::path::is_storage_name;
use sirius_asset_layout::Options;
use std::collections::HashSet;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub providers: Vec<Provider>,
    #[serde(default = "concurrency")]
    pub concurrency: usize,
    #[serde(default = "attempts")]
    pub attempts: usize,
    #[serde(default = "timeout")]
    pub object_timeout_seconds: u64,
    #[serde(default = "delay")]
    pub retry_delay_ms: u64,
    #[serde(default)]
    pub remove_local_after_upload: bool,
}
fn concurrency() -> usize {
    4
}
fn attempts() -> usize {
    3
}
fn timeout() -> u64 {
    300
}
fn delay() -> u64 {
    500
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub name: String,
    #[serde(default = "prefix")]
    pub prefix: String,
    #[serde(default)]
    pub public_base_url: Option<String>,
    /// `publication` (default): immutable `PREFIX/REGION/publications/UUID/` trees with
    /// numbered resource directories. `stable`: readable keys updated in place under `PREFIX/`.
    #[serde(default)]
    pub layout: Layout,
    pub backend: Backend,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Layout {
    #[default]
    Publication,
    Stable {
        #[serde(default = "stable_strip_prefixes")]
        strip_prefixes: Vec<String>,
        #[serde(default = "stable_lowercase")]
        lowercase: bool,
        /// Delete keys listed in the previous manifest that this export no longer produces.
        #[serde(default)]
        prune: bool,
        /// Partial publication (see `Options::max_failed_resources`).
        #[serde(default)]
        max_failed_resources: usize,
    },
}
pub(super) fn stable_strip_prefixes() -> Vec<String> {
    Options::default().strip_prefixes
}
fn stable_lowercase() -> bool {
    Options::default().lowercase
}
impl Layout {
    pub(super) fn prune(&self) -> bool {
        matches!(self, Layout::Stable { prune: true, .. })
    }
    /// How the keys of a stable layout are planned.
    pub(super) fn stable(&self) -> Option<Options> {
        match self {
            Layout::Publication => None,
            Layout::Stable {
                strip_prefixes,
                lowercase,
                max_failed_resources,
                ..
            } => Some(Options {
                strip_prefixes: strip_prefixes.clone(),
                lowercase: *lowercase,
                max_failed_resources: *max_failed_resources,
            }),
        }
    }
}
fn prefix() -> String {
    "assets".into()
}
impl Config {
    /// Validate every operational Sirius region without performing storage I/O.
    pub fn validate(&self) -> Result<(), Error> {
        for region in [Region::Jp, Region::Hk, Region::En, Region::Kr] {
            self.resolved(region)?.validate_resolved()?;
        }
        Ok(())
    }
    /// The names of all variables that the providers read. Credentials can also be in a file, which is not
    /// among them.
    pub fn secret_env_names(&self) -> impl Iterator<Item = &str> {
        self.providers
            .iter()
            .flat_map(|provider| provider.backend.secret_env_names())
    }
    /// Failed resources an export may contain and still be published: every provider must use
    /// a stable layout that allows them (an immutable publication tree cannot be partial).
    pub fn max_failed_resources(&self) -> usize {
        self.providers
            .iter()
            .map(|p| p.layout.stable().map_or(0, |o| o.max_failed_resources))
            .min()
            .unwrap_or(0)
    }
    pub(super) fn resolved(&self, region: Region) -> Result<Self, Error> {
        if region == Region::Cn {
            return Err(Error::ReservedRegion);
        }
        let mut resolved = self.clone();
        resolved.providers = self
            .providers
            .iter()
            .map(|p| p.resolved(region))
            .collect::<Result<_, _>>()?;
        Ok(resolved)
    }
    pub(super) fn validate_resolved(&self) -> Result<(), Error> {
        if self.providers.is_empty()
            || self.providers.len() > 16
            || !(1..=32).contains(&self.concurrency)
            || !(1..=8).contains(&self.attempts)
            || !(1..=3600).contains(&self.object_timeout_seconds)
            || !(1..=10_000).contains(&self.retry_delay_ms)
        {
            return Err(Error::Config);
        }
        let mut names = HashSet::new();
        for p in &self.providers {
            PublicReadPolicy::of(&p.backend)?;
            p.public_base()?;
            if !is_storage_name(&p.name)
                || !names.insert(&p.name)
                || p.prefix.len() > 512
                || !p.prefix.split('/').all(is_storage_name)
            {
                return Err(Error::Config);
            }
            p.backend.validate()?;
            if let Some(options) = p.layout.stable() {
                options.validate()?;
            }
        }
        Ok(())
    }
}
impl Provider {
    pub(super) fn resolved(&self, region: Region) -> Result<Self, Error> {
        let mut value = self.clone();
        value.prefix = region_template(&self.prefix, region)?;
        value.public_base_url = self
            .public_base_url
            .as_ref()
            .map(|s| region_template(s, region))
            .transpose()?;
        match &mut value.backend {
            Backend::Local { directory } => {
                if let Some(text) = directory.to_str() {
                    *directory = region_template(text, region)?.into();
                }
            }
            Backend::S3 {
                bucket, endpoint, ..
            } => {
                *bucket = region_template(bucket, region)?;
                *endpoint = region_template(endpoint, region)?;
            }
        }
        Ok(value)
    }
    pub(super) fn public_base(&self) -> Result<Option<reqwest::Url>, Error> {
        let Some(value) = &self.public_base_url else {
            return Ok(None);
        };
        let url = reqwest::Url::parse(value).map_err(|_| Error::Config)?;
        if value.len() > 2048
            || value.chars().any(char::is_whitespace)
            || value.contains('\\')
            || url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Config);
        }
        Ok(Some(url))
    }
}
