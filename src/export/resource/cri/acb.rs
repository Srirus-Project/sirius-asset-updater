//! ACB waveforms: stage and CPU permits, decoded or stored output and cue metadata.
use crate::{
    export::{cri::is_hca, err, recorder::write_json, ExportConfig, ResourceReport},
    Error,
};
use std::{fs, io::Cursor, path::Path};

impl ExportConfig {
    pub(in crate::export) fn acb(
        &self,
        bytes: &[u8],
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        root: &Path,
    ) -> Result<(), Error> {
        if self.cri.acb == crate::export_options::ContainerMode::Preserve {
            return self.preserve_cri(bytes, output, root, "acb", report);
        }
        let _stage = self.stage_gates.acquire(
            &self.effective_stage_limits()?,
            crate::stage_limits::Stage::Acb,
            &self.cancel,
        )?;
        use cridecoder::acb::{AfsArchive, TrackList, UtfTable};
        let cpu = self.acquire_cpu(self.cpu_deadline())?;
        let utf = UtfTable::new(Cursor::new(bytes)).map_err(err)?;
        let tracks = TrackList::new(&utf).map_err(err)?;
        if tracks.tracks.iter().any(|t| t.is_stream) {
            return Err(err("ACB requires external AWB"));
        }
        let embedded = utf
            .rows
            .first()
            .and_then(|r| r.get("AwbFile"))
            .and_then(|v| v.as_bytes())
            .ok_or_else(|| err("ACB has no embedded AWB"))?;
        let mut awb = AfsArchive::new(Cursor::new(embedded)).map_err(err)?;
        let entries = awb.files.clone();
        if entries.is_empty() {
            return Err(err("ACB contains no waveforms"));
        }
        for track in &tracks.tracks {
            if !entries.iter().any(|e| e.cue_id == track.wav_id) {
                return Err(err("cue references absent waveform"));
            }
        }
        drop(cpu);
        for (i, entry) in entries.into_iter().enumerate() {
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let hca_stage = self.stage_gates.acquire(
                &self.effective_stage_limits()?,
                crate::stage_limits::Stage::Hca,
                &self.cancel,
            )?;
            let cpu = self.acquire_cpu(self.cpu_deadline())?;
            let hca = awb.file_data(entry).map_err(err)?;
            if !is_hca(&hca) {
                // ADX and other waveforms are published as stored, like the original updater.
                drop(cpu);
                drop(hca_stage);
                let prior: u64 = report.outputs.iter().map(|o| o.bytes).sum();
                if prior.saturating_add(hca.len() as u64) > self.max_resource_output_bytes {
                    return Err(Error::Size);
                }
                let extension = if hca.starts_with(&[0x80, 0x00]) {
                    "adx"
                } else {
                    "bin"
                };
                let target = output.join(format!("{i:05}.{extension}"));
                fs::write(&target, &hca).map_err(err)?;
                self.record(root, &target, "acb_raw_waveform", report)?;
                let cues: Vec<_> = tracks
                    .tracks
                    .iter()
                    .filter(|t| t.wav_id == entry.cue_id)
                    .map(|c| (&c.name, c.cue_id, entry.cue_id))
                    .collect();
                let target = output.join(format!("{i:05}.cues.json"));
                write_json(&target, &cues)?;
                self.record(root, &target, "cue_metadata", report)?;
                continue;
            }
            let mut decoder = cridecoder::HcaDecoder::from_reader(Cursor::new(hca)).map_err(err)?;
            decoder.set_encryption_key(key, awb.subkey as u64);
            let info = decoder.info();
            let bytes = (info.block_count as u64)
                .checked_mul(1024)
                .and_then(|n| n.checked_mul(info.channel_count as u64 * 2))
                .ok_or(Error::Size)?;
            let prior: u64 = report.outputs.iter().map(|o| o.bytes).sum();
            if bytes.saturating_add(prior).saturating_add(44) > self.max_resource_output_bytes {
                return Err(Error::Size);
            }
            let target = output.join(format!("{i:05}.wav"));
            decoder
                .decode_to_wav(&mut fs::File::create(&target).map_err(err)?)
                .map_err(err)?;
            drop(cpu);
            drop(hca_stage);
            self.media_check(&target)?;
            self.record_audio(root, &target, "hca", report)?;
            let cues: Vec<_> = tracks
                .tracks
                .iter()
                .filter(|t| t.wav_id == entry.cue_id)
                .map(|c| (&c.name, c.cue_id, entry.cue_id))
                .collect();
            let target = output.join(format!("{i:05}.cues.json"));
            write_json(&target, &cues)?;
            self.record(root, &target, "cue_metadata", report)?;
        }
        Ok(())
    }
}
