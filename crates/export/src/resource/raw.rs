//! Verified copy of the stored source bundle.
use crate::{err, file_err, Exporter};
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::Error;
use sirius_asset_files::copy::exact_blocking;
use sirius_asset_journal::report::{OutputRecord, ResourceReport};
use std::{fs, path::Path};

impl Exporter {
    pub(crate) fn copy_raw_bundle(
        &self,
        source: &Path,
        root: &Path,
        asset: &AssetReceipt,
        raw: &sirius_asset_journal::raw_bundles::Config,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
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
        let copied = exact_blocking(&mut input, &mut output, metadata.len(), &self.cancel)
            .map_err(file_err)?;
        if copied.sha256 != asset.stored_sha256 {
            return Err(Error::Verification);
        }
        report.outputs.push(OutputRecord {
            path: relative,
            kind: sirius_asset_journal::raw_bundles::KIND.into(),
            bytes: copied.bytes,
            sha256: copied.sha256,
            object: None,
        });
        report.raw_bundle = self.rules.raw.reason(&asset.relative_path);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
