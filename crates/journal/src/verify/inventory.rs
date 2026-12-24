//! The temporary allowlist of verified files, one JSON line per file.
use serde::{Deserialize, Serialize};
use sirius_asset_core::Error;
use tokio::io::AsyncWriteExt;

#[derive(Deserialize, Serialize)]
pub struct Object {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

pub(super) struct Writer {
    inventory: tempfile::NamedTempFile,
    target: tokio::fs::File,
}
impl Writer {
    pub(super) fn create() -> Result<Self, Error> {
        let inventory = tempfile::NamedTempFile::new().map_err(|_| Error::Io)?;
        let target = tokio::fs::File::from_std(inventory.reopen().map_err(|_| Error::Io)?);
        Ok(Self { inventory, target })
    }
    pub(super) async fn append(&mut self, object: &Object) -> Result<(), Error> {
        let mut bytes = sonic_rs::to_vec(object).map_err(|_| Error::Verification)?;
        bytes.push(b'\n');
        self.target.write_all(&bytes).await.map_err(|_| Error::Io)
    }
    pub(super) async fn finish(mut self) -> Result<tempfile::NamedTempFile, Error> {
        self.target.flush().await.map_err(|_| Error::Io)?;
        self.target.sync_all().await.map_err(|_| Error::Io)?;
        Ok(self.inventory)
    }
}
