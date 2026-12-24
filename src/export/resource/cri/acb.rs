//! ACB waveforms: stage and CPU permits, decoded or stored output and cue metadata.
use crate::{
    export::{err, recorder::write_json, ExportConfig},
    Error,
};
use sirius_asset_admission::stages::Stage;
use sirius_asset_cri::{
    acb::{waveform_extension, Acb},
    hca::{is_hca, Hca},
};
use sirius_asset_journal::options::ContainerMode;
use sirius_asset_journal::report::ResourceReport;
use std::{fs, path::Path};

impl ExportConfig {
    pub(in crate::export) fn acb(
        &self,
        bytes: &[u8],
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        root: &Path,
    ) -> Result<(), Error> {
        if self.cri.acb == ContainerMode::Preserve {
            return self.preserve_cri(bytes, output, root, "acb", report);
        }
        let _stage = self.admission().stage(Stage::Acb)?;
        let mut acb = {
            let _cpu = self.admission().cpu()?;
            Acb::parse(bytes)?
        };
        for (i, waveform) in acb.waveforms().into_iter().enumerate() {
            self.admission().check_cancelled()?;
            let hca_stage = self.admission().stage(Stage::Hca)?;
            let cpu = self.admission().cpu()?;
            let data = acb.read(waveform)?;
            if is_hca(&data) {
                let mut hca = Hca::open(data, key, acb.subkey())?;
                let bytes = hca.pcm_bytes().ok_or(Error::Size)?;
                self.check_size(report, bytes.saturating_add(44))?;
                let target = output.join(format!("{i:05}.wav"));
                hca.write_wav(&mut fs::File::create(&target).map_err(err)?)?;
                drop(cpu);
                drop(hca_stage);
                self.media().check_file(&target)?;
                self.record_audio(root, &target, "hca", report)?;
            } else {
                // ADX and other waveforms are published as stored, like the original updater.
                drop(cpu);
                drop(hca_stage);
                self.check_size(report, data.len() as u64)?;
                let target = output.join(format!("{i:05}.{}", waveform_extension(&data)));
                fs::write(&target, &data).map_err(err)?;
                self.record(root, &target, "acb_raw_waveform", report)?;
            }
            let cues: Vec<_> = acb
                .cues(waveform)
                .map(|cue| (cue.name, cue.id, cue.waveform))
                .collect();
            let target = output.join(format!("{i:05}.cues.json"));
            write_json(&target, &cues)?;
            self.record(root, &target, "cue_metadata", report)?;
        }
        Ok(())
    }
}
