//! The document of the `publish` and `plan-storage` commands.
use crate::region::Region;
use serde::Deserialize;
use std::path::PathBuf;

pub use sirius_asset_storage::Config;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    #[serde(default)]
    pub logging: Option<sirius_asset_logging::Config>,
    pub input: PathBuf,
    pub region: Region,
    pub storage: Config,
}
