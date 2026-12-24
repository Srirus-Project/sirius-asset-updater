//! Files for Live2D players, beside the fields that they are made of.
use super::Shared;
use crate::Exporter;
use sirius_asset_core::Error;
use sirius_asset_journal::{options::live2d::MOTION3_KIND, report::ResourceReport};
use sirius_asset_unity::Object;
use std::path::Path;

impl Exporter {
    /// The motion file of an object that is a Cubism fade motion, if the configuration wants it.
    pub(super) fn motion3(
        &self,
        object: Object<'_>,
        output: &Path,
        shared: &mut Shared,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        if !self.config.live2d.motion3 {
            return Ok(());
        }
        let motion = {
            let _cpu = self.admission().cpu()?;
            shared.motions.motion3(object, self.decode_limit())?
        };
        let Some(motion) = motion else {
            return Ok(());
        };
        self.check_size(report, motion.len() as u64)?;
        self.admission().check_cancelled()?;
        let name = format!("{}.motion3.json", object.stem());
        self.write_object(output, &name, motion, MOTION3_KIND, report)
    }
}

#[cfg(test)]
mod tests;
