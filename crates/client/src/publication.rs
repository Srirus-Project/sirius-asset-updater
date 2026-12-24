//! The download directory. It is filled under a private name and becomes visible, complete with its
//! receipt, through one rename.
use sirius_asset_catalog::{directory, Receipt};
use sirius_asset_core::Error;
use sirius_asset_files::staged;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Fails early when the output directory cannot be created or written to.
pub(crate) async fn check_output(output: &Path) -> Result<(), Error> {
    create_output(output).await?;
    staged::directory(output, ".preflight-")?
        .close()
        .map_err(|_| Error::Io)
}
async fn create_output(output: &Path) -> Result<(), Error> {
    tokio::fs::create_dir_all(output)
        .await
        .map_err(|_| Error::Io)
}

/// A download in progress. The private staging directory is removed on error/cancellation; neither
/// catalog nor receipt becomes visible as a finished run until the directory rename succeeds.
pub(crate) struct Publication {
    staging: TempDir,
}
impl Publication {
    pub(crate) async fn stage(output: &Path) -> Result<Self, Error> {
        create_output(output).await?;
        Ok(Self {
            staging: staged::directory(output, ".catalog-")?,
        })
    }
    pub(crate) fn path(&self) -> &Path {
        self.staging.path()
    }
    pub(crate) async fn write_receipt(&self, receipt: &Receipt) -> Result<(), Error> {
        let bytes = sonic_rs::to_vec_pretty(receipt).map_err(|_| Error::Io)?;
        staged::write(&self.path().join(directory::RECEIPT), &bytes).await
    }
    pub(crate) async fn publish(self, target: PathBuf) -> Result<PathBuf, Error> {
        tokio::fs::rename(self.staging.path(), &target)
            .await
            .map_err(|_| Error::Io)?;
        Ok(target)
    }
}
