//! CRI containers: format detection, preserved containers and the alpha track split.
mod acb;
mod sequence;
mod usm;

use crate::{err, Exporter};
use sirius_asset_core::Error;
use sirius_asset_cri::{container::Container, usm::split_alpha_usm};
use sirius_asset_journal::{
    options::ContainerMode,
    outputs::{self, kind},
    report::ResourceReport,
};
use std::{fs, path::Path};

impl Exporter {
    fn preserve_cri(
        &self,
        bytes: &[u8],
        output: &Path,
        root: &Path,
        extension: &str,
        kind: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        self.admission().check_cancelled()?;
        self.check_size(report, bytes.len() as u64)?;
        let path = output.join(format!("container.{extension}"));
        fs::write(&path, bytes).map_err(err)?;
        self.record(root, &path, kind, report)
    }
    pub(crate) fn cri(
        &self,
        path: &Path,
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let bytes = fs::read(path).map_err(err)?;
        if Container::of(&bytes)? == Container::Acb {
            return self.acb(&bytes, output, key, report, output);
        }
        if self.config.cri.usm == ContainerMode::Preserve {
            return self.preserve_cri(&bytes, output, output, "usm", kind::USM_CONTAINER, report);
        }
        let split = {
            let _cpu = self.admission().cpu()?;
            split_alpha_usm(&bytes)?
        };
        if let Some((color, alpha)) = split {
            for (name, data) in [(outputs::COLOR, color), (outputs::ALPHA, alpha)] {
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
