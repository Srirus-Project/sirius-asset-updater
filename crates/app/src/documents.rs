//! The documents a profile names, with the rules a profile adds to them. A job reads the ones it needs once,
//! before it does anything else, and works with these values to its end. A dry run judges the same read.
//! Nothing is kept between two uses: each reads the files and their environment overrides again.
use crate::profiles::Profile;
use sirius_asset_client as client;
use sirius_asset_config::Document;
use sirius_asset_core::Error;
use sirius_asset_export::ExportConfig;
use sirius_asset_jobs::Operation;
use sirius_asset_storage::Config as StorageConfig;
use std::path::Path;

/// What one read found; `None` for a document the operation does not use. Each is judged for itself, so that
/// a preview can name every invalid one.
pub(crate) struct Documents {
    pub(crate) download: Option<Result<client::Config, Error>>,
    pub(crate) export: Option<Result<ExportConfig, Error>>,
    pub(crate) storage: Option<Result<StorageConfig, Error>>,
}
impl Documents {
    pub(crate) fn read(profile: &Profile, operation: Operation) -> Self {
        let export_config = match operation {
            Operation::Update | Operation::Export => profile.export_config.as_deref(),
            Operation::Verify => None,
        };
        // Only an export has something to publish.
        let storage_config = export_config.and(profile.storage_config.as_deref());
        Self {
            download: (operation == Operation::Update).then(|| {
                let path = profile.download_config.as_deref().ok_or(Error::Config)?;
                download(profile, path)
            }),
            export: export_config.map(|path| export(profile, path)),
            storage: storage_config.map(|path| storage(profile, path)),
        }
    }
    /// Whether the download may leave out more files than the export may lack. Every missing file is a
    /// failed resource of the export, so such a job could fail only after hours of work.
    pub(crate) fn allow_too_many_missing_files(&self) -> bool {
        let storage = self.storage.as_ref().map(Result::as_ref).transpose();
        let (Some(Ok(download)), Some(Ok(_)), Ok(storage)) =
            (&self.download, &self.export, storage)
        else {
            return false;
        };
        let assets = download.assets.as_ref();
        assets.is_some_and(|assets| assets.max_missing_files > max_failed(storage))
    }
    /// The settings of a job, or the first error in the order of its steps. What two documents say about
    /// one thing is compared after each of them for itself.
    pub(crate) fn settings(self) -> Result<Settings, Error> {
        let contradiction = self.allow_too_many_missing_files();
        let download = self.download.transpose()?;
        let export = self.export.transpose()?;
        let storage = self.storage.transpose()?;
        if contradiction {
            return Err(Error::Config);
        }
        Ok(Settings {
            download,
            export: export.map(|config| ExportSettings {
                config,
                max_failed: max_failed(storage.as_ref()),
                storage,
            }),
        })
    }
}
/// Partial publication is opt-in per storage layout; without storage every failed resource fails the job.
fn max_failed(storage: Option<&StorageConfig>) -> usize {
    storage.map_or(0, StorageConfig::max_failed_resources)
}
/// Everything a job is told by documents, from its start to its end.
pub(crate) struct Settings {
    /// Absent when the job works on the input of its profile.
    pub(crate) download: Option<client::Config>,
    pub(crate) export: Option<ExportSettings>,
}
pub(crate) struct ExportSettings {
    pub(crate) config: ExportConfig,
    /// The most resources that may fail in an export that still counts as a success.
    pub(crate) max_failed: usize,
    pub(crate) storage: Option<StorageConfig>,
}

/// The document must belong to the profile's region. Logging is configured by the service only.
pub(crate) fn download(profile: &Profile, path: &Path) -> Result<client::Config, Error> {
    let config: client::Config = sirius_asset_config::load(path, Document::Download)?;
    if config.region != profile.region || config.logging.is_some() {
        return Err(Error::Config);
    }
    config.validate()?;
    Ok(config)
}
/// Publication needs the exported files to be kept.
pub(crate) fn export(profile: &Profile, path: &Path) -> Result<ExportConfig, Error> {
    let config: ExportConfig = sirius_asset_config::load(path, Document::Export)?;
    if config.logging.is_some() || (profile.storage_config.is_some() && !config.retain_outputs) {
        return Err(Error::Config);
    }
    config.validate()?;
    Ok(config)
}
/// Two stable trees of one document may not overlap. Those of other profiles are not looked at.
pub(crate) fn storage(profile: &Profile, path: &Path) -> Result<StorageConfig, Error> {
    let config: StorageConfig = sirius_asset_config::load(path, Document::Storage)?;
    config.validate()?;
    config.stable_targets(profile.region)?;
    Ok(config)
}
