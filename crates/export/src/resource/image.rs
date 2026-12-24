//! Image renditions of one decoded picture.
use crate::{err, Exporter};
use sirius_asset_core::Error;
use sirius_asset_journal::{options::ImageFormats, report::ResourceReport};
use sirius_asset_unity::image::{encode, Picture};
use std::{fs, path::Path};

impl Exporter {
    /// Decode once in the caller, then encode/write/verify one rendition at a time.
    pub(super) fn image_outputs(
        &self,
        picture: &Picture,
        formats: &ImageFormats,
        output: &Path,
        stem: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        for format in formats.iter() {
            self.admission().check_cancelled()?;
            // The next encoding cannot fit when nothing remains.
            self.check_size(report, 1)?;
            let data = {
                let _cpu = self.admission().cpu()?;
                encode(picture, format, self.decode_limit())?
            };
            self.check_size(report, data.len() as u64)?;
            self.admission().check_cancelled()?;
            let target = output.join(format!("{stem}{}", format.extension()));
            fs::write(&target, &data).map_err(err)?;
            drop(data);
            self.record(output, &target, format.kind(), report)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
