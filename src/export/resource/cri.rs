//! CRI containers: format detection, preserved containers and the alpha track split.
mod acb;
mod usm;

use crate::{
    export::{cri::split_alpha_usm, err, ExportConfig, ResourceReport},
    Error,
};
use std::{fs, path::Path};

impl ExportConfig {
    fn preserve_cri(
        &self,
        bytes: &[u8],
        output: &Path,
        root: &Path,
        extension: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let prior: u64 = report.outputs.iter().map(|r| r.bytes).sum();
        if prior.saturating_add(bytes.len() as u64) > self.max_resource_output_bytes {
            return Err(Error::Size);
        }
        let path = output.join(format!("container.{extension}"));
        fs::write(&path, bytes).map_err(err)?;
        self.record(root, &path, &format!("cri_{extension}_container"), report)
    }
    pub(in crate::export) fn cri(
        &self,
        path: &Path,
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let bytes = fs::read(path).map_err(err)?;
        if bytes.starts_with(b"@UTF") {
            return self.acb(&bytes, output, key, report, output);
        }
        if !bytes.starts_with(b"CRID") {
            return Err(err("unknown CRI container"));
        }
        if self.cri.usm == crate::export_options::ContainerMode::Preserve {
            return self.preserve_cri(&bytes, output, output, "usm", report);
        }
        let split = {
            let _cpu = self.acquire_cpu(self.cpu_deadline())?;
            split_alpha_usm(&bytes)?
        };
        if let Some((color, alpha)) = split {
            for (name, data) in [("color", color), ("alpha", alpha)] {
                let directory = output.join(name);
                fs::create_dir(&directory).map_err(err)?;
                self.usm(data, &directory, key, report, output)?;
            }
            return Ok(());
        }
        self.usm(bytes, output, key, report, output)
    }
}

#[cfg(test)]
mod tests;
