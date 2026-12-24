//! The kinds of configuration documents.

/// Which document an override prefix addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    /// Download/update configuration (`SIRIUS_ASSET_CONFIG_PATH`, service `download_config`).
    Download,
    /// Export configuration (`export CONFIG`, service `export_config`).
    Export,
    /// Service configuration (`serve CONFIG`).
    Service,
    /// Service profile `storage_config`.
    Storage,
    /// `publish`/`plan-storage` command documents.
    Publish,
    /// Remote download-configuration bootstrap (`SIRIUS_ASSET_CONFIG_SOURCE__*`); built only
    /// from the environment, never read from a file.
    ConfigSource,
}
impl Document {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Download => "SIRIUS_ASSET__",
            Self::Export => "SIRIUS_ASSET_EXPORT__",
            Self::Service => "SIRIUS_ASSET_SERVICE__",
            Self::Storage => "SIRIUS_ASSET_STORAGE__",
            Self::Publish => "SIRIUS_ASSET_PUBLISH__",
            Self::ConfigSource => "SIRIUS_ASSET_CONFIG_SOURCE__",
        }
    }
}
