//! Verified copy of the stored source bundle.
use crate::{
    export::{err, ExportConfig},
    Error,
};
use sha2::{Digest, Sha256};
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_journal::report::{OutputRecord, ResourceReport};
use std::{fs, io::Write, path::Path};

impl ExportConfig {
    pub(in crate::export) fn copy_raw_bundle(
        &self,
        source: &Path,
        root: &Path,
        asset: &AssetReceipt,
        raw: &sirius_asset_journal::raw_bundles::Config,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        use std::io::Read;
        let metadata = fs::symlink_metadata(source).map_err(err)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(Error::Verification);
        }
        self.check_size(report, metadata.len())?;
        let relative = raw.output_path(&asset.relative_path)?;
        let target = root.join(&relative);
        fs::create_dir_all(target.parent().ok_or(Error::AssetPath)?).map_err(err)?;
        let mut input = fs::File::open(source).map_err(err)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(err)?;
        let mut bytes = 0u64;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            self.admission().check_cancelled()?;
            let n = input.read(&mut buffer).map_err(err)?;
            if n == 0 {
                break;
            }
            bytes = bytes.checked_add(n as u64).ok_or(Error::Size)?;
            if bytes > metadata.len() {
                return Err(Error::Size);
            }
            digest.update(&buffer[..n]);
            output.write_all(&buffer[..n]).map_err(err)?;
        }
        let sha256 = hex::encode(digest.finalize());
        if bytes != metadata.len() || sha256 != asset.stored_sha256 {
            return Err(Error::Verification);
        }
        report.outputs.push(OutputRecord {
            path: relative,
            kind: sirius_asset_journal::raw_bundles::KIND.into(),
            bytes,
            sha256,
            object: None,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
