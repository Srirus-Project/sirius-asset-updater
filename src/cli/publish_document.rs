//! The document of the `publish` and `plan-storage` commands.
use serde::Deserialize;
use sirius_asset_core::region::Region;
use sirius_asset_storage::Config;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishDocument {
    #[serde(default)]
    pub logging: Option<sirius_asset_logging::Config>,
    pub input: PathBuf,
    pub region: Region,
    pub storage: Config,
}
