//! Audio renditions of one decoded WAV file.
use super::Failure;
use crate::export::{err, ExportConfig};
use sirius_asset_journal::report::ResourceReport;
use std::{
    fs,
    path::{Path, PathBuf},
};

impl ExportConfig {
    pub(super) fn record_audio(
        &self,
        root: &Path,
        wav: &Path,
        codec: &str,
        report: &mut ResourceReport,
    ) -> Result<PathBuf, Failure> {
        use sirius_asset_journal::options::AudioExport;
        let flac = self.audio.contains(AudioExport::Flac);
        // At least one lossless preservation representation always remains.
        let keep_wav = self.audio.contains(AudioExport::Wav) || !flac;
        let mp3 = if self.audio.contains(AudioExport::Mp3) {
            Some(self.media().encode_mp3(wav, root)?)
        } else {
            None
        };
        if keep_wav {
            self.record(root, wav, &format!("{codec}_wav"), report)?;
        }
        if let Some(mp3) = mp3 {
            self.record(root, &mp3, &format!("{codec}_mp3"), report)?;
        }
        if !flac {
            return Ok(wav.into());
        }
        let target = self.media().encode_flac(wav, root)?;
        self.record(root, &target, &format!("{codec}_flac"), report)?;
        if !keep_wav {
            fs::remove_file(wav).map_err(err)?;
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests;
