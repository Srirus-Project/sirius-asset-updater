//! Named pipelines a client may start: which documents they use and for which region.
use crate::documents;
use serde::Deserialize;
use sirius_asset_core::{region::Region, Error};
use sirius_asset_jobs::{Operation, Request};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub region: Region,
    pub download_config: Option<PathBuf>,
    pub export_config: Option<PathBuf>,
    pub storage_config: Option<PathBuf>,
    /// Configured source for standalone verify/export. Update uses its own publication.
    pub input: Option<PathBuf>,
}
impl Profile {
    fn supports(&self, op: Operation) -> bool {
        match op {
            Operation::Update => self.download_config.is_some(),
            Operation::Export => self.input.is_some() && self.export_config.is_some(),
            Operation::Verify => self.input.is_some(),
        }
    }
}
/// The profile that may run `request`.
pub(crate) fn select<'a>(
    profiles: &'a BTreeMap<String, Profile>,
    request: &Request,
) -> Option<&'a Profile> {
    profiles
        .get(&request.profile)
        .filter(|p| p.region == request.region && p.supports(request.operation))
}
/// Reads and checks the documents of every profile in name order. Returns the secrets they use,
/// which must not be shared with a completion receiver.
pub(crate) fn validate(profiles: &BTreeMap<String, Profile>) -> Result<Vec<String>, Error> {
    let mut secrets = Vec::new();
    for (name, profile) in profiles {
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || profile.region == Region::Cn
        {
            return Err(Error::Config);
        }
        if let Some(path) = &profile.download_config {
            let config = documents::download(profile, path)?;
            config.validate()?;
            for key in std::iter::once(&config.internal_token_env)
                .chain(config.refresh_token_env.iter())
                .chain(config.cdn_roots.values().map(|auth| &auth.credential_env))
                .chain(config.cdn_roots.values().map(|auth| &auth.username_env))
            {
                if let Ok(secret) = std::env::var(key) {
                    secrets.push(secret);
                }
            }
        }
        if let Some(path) = &profile.export_config {
            documents::export(profile, path)?.validate()?;
        }
        if let Some(path) = &profile.storage_config {
            if profile.export_config.is_none() {
                return Err(Error::Config);
            }
            documents::storage(path)?.validate()?;
        }
    }
    Ok(secrets)
}
