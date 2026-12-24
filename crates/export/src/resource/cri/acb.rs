//! ACB waveforms: stage and CPU permits, decoded or stored output and cue metadata.
use super::sequence::Waves;
use crate::{err, recorder::write_json, Exporter};
use sirius_asset_admission::stages::Stage;
use sirius_asset_core::{log, Error};
use sirius_asset_cri::{
    acb::{waveform_extension, Acb},
    hca::{is_hca, Hca},
};
use sirius_asset_journal::{
    options::ContainerMode,
    outputs::{cue_file, kind, waveform_index},
    report::ResourceReport,
};
use std::{fs, path::Path};

impl Exporter {
    pub(crate) fn acb(
        &self,
        bytes: &[u8],
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        root: &Path,
    ) -> Result<(), Error> {
        if self.config.cri.acb == ContainerMode::Preserve {
            return self.preserve_cri(bytes, output, root, "acb", kind::ACB_CONTAINER, report);
        }
        let _stage = self.admission().stage(Stage::Acb)?;
        let mut acb = {
            let _cpu = self.admission().cpu()?;
            Acb::parse(bytes)?
        };
        if acb.cues_without_waveform() > 0 {
            tracing::warn!(
                target: log::EXPORT,
                stage = "cue_without_waveform",
                failed = acb.cues_without_waveform(),
                "Cues of an ACB refer to waveforms that are streamed or missing; the others are exported"
            );
        }
        let mut waves = Waves::default();
        for (i, waveform) in acb.waveforms().into_iter().enumerate() {
            self.admission().check_cancelled()?;
            let index = waveform_index(i);
            let hca_stage = self.admission().stage(Stage::Hca)?;
            let cpu = self.admission().cpu()?;
            let data = acb.read(waveform)?;
            let first = report.outputs.len();
            let mut shape = None;
            if is_hca(&data) {
                let mut hca = Hca::open(data, key, acb.subkey())?;
                shape = Some(hca.shape());
                let bytes = hca.pcm_bytes().ok_or(Error::Size)?;
                self.check_size(report, bytes.saturating_add(44))?;
                let target = output.join(format!("{index}.wav"));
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
                let target = output.join(format!("{index}.{}", waveform_extension(&data)));
                fs::write(&target, &data).map_err(err)?;
                self.record(root, &target, "acb_raw_waveform", report)?;
            }
            waves.insert(waveform.id(), shape, &report.outputs[first..]);
            let cues: Vec<_> = acb
                .cues(waveform)
                .map(|cue| (cue.name, cue.id, cue.waveform))
                .collect();
            let target = output.join(cue_file(&index));
            write_json(&target, &cues)?;
            self.record(root, &target, kind::CUE_METADATA, report)?;
        }
        self.sequence_files(bytes, &acb, &waves, output, root, report)
    }
}
