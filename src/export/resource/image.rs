//! Image renditions of one decoded picture.
use crate::{
    export::{err, ExportConfig, ResourceReport},
    Error,
};
use std::{fs, path::Path};

impl ExportConfig {
    /// Decode once in the caller, then encode/write/verify one rendition at a time.
    pub(in crate::export) fn image_outputs(
        &self,
        image: &unity_rs_core::texture::RgbaImage,
        order: unity_rs_core::image_export::ImageRowOrder,
        output: &Path,
        stem: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        for format in self.image.iter() {
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let prior: u64 = report.outputs.iter().map(|o| o.bytes).sum();
            let remaining = self.max_resource_output_bytes.saturating_sub(prior);
            if remaining == 0 {
                return Err(Error::Size);
            }
            let cpu = self.acquire_cpu(self.cpu_deadline())?;
            let data = format.encode(
                image,
                order,
                self.max_resource_output_bytes.min(512 * 1024 * 1024),
            )?;
            drop(cpu);
            if data.len() as u64 > remaining {
                return Err(Error::Size);
            }
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let target = output.join(format!("{stem}{}", format.native().extension()));
            fs::write(&target, &data).map_err(err)?;
            drop(data);
            self.record(output, &target, format.native().payload_kind(), report)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
