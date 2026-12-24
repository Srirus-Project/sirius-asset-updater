//! The documents a profile names, with the rules a profile adds to them. Nothing is kept: every
//! use reads the file and its environment overrides again.
use super::profiles::Profile;
use crate::Error;
use sirius_asset_client as client;
use sirius_asset_config::Document;
use sirius_asset_export::ExportConfig;
use std::path::Path;

/// The document must belong to the profile's region. Logging is configured by the service only.
pub(super) fn download(profile: &Profile, path: &Path) -> Result<client::Config, Error> {
    let config: client::Config = sirius_asset_config::load(path, Document::Download)?;
    if config.region != profile.region || config.logging.is_some() {
        return Err(Error::Config);
    }
    Ok(config)
}
/// Publication needs the exported files to be kept.
pub(super) fn export(profile: &Profile, path: &Path) -> Result<ExportConfig, Error> {
    let config: ExportConfig = sirius_asset_config::load(path, Document::Export)?;
    if config.logging.is_some() || (profile.storage_config.is_some() && !config.retain_outputs) {
        return Err(Error::Config);
    }
    Ok(config)
}
pub(super) fn storage(path: &Path) -> Result<sirius_asset_storage::Config, Error> {
    sirius_asset_config::load(path, Document::Storage)
}
