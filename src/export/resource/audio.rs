//! Audio renditions of one decoded WAV file and their verification.
use crate::{
    export::{err, media::pcm_identity, ExportConfig, ResourceReport},
    Error,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

impl ExportConfig {
    pub(in crate::export) fn record_audio(
        &self,
        root: &Path,
        wav: &Path,
        codec: &str,
        report: &mut ResourceReport,
    ) -> Result<PathBuf, Error> {
        use crate::export_options::AudioExport;
        let flac = self.audio.contains(AudioExport::Flac);
        // At least one lossless preservation representation always remains.
        let keep_wav = self.audio.contains(AudioExport::Wav) || !flac;
        let mp3 = if self.audio.contains(AudioExport::Mp3) {
            Some(self.encode_mp3(root, wav)?)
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
        let target = wav.with_extension("flac");
        self.encode_media(
            crate::media_backend::Encoding::Flac,
            wav,
            &target,
            &[
                "-protocol_whitelist".into(),
                "file,pipe".into(),
                "-i".into(),
                wav.as_os_str().to_owned(),
                "-map".into(),
                "0:a:0".into(),
                "-c:a".into(),
                "flac".into(),
                "-compression_level".into(),
                "12".into(),
                target.as_os_str().to_owned(),
            ],
        )?;
        let decoded = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile_in(root)
            .map_err(err)?;
        self.ffmpeg(&[
            "-y".into(),
            "-protocol_whitelist".into(),
            "file,pipe".into(),
            "-i".into(),
            target.as_os_str().to_owned(),
            "-map".into(),
            "0:a:0".into(),
            "-c:a".into(),
            "pcm_s16le".into(),
            decoded.path().as_os_str().to_owned(),
        ])?;
        let original = fs::read(wav).map_err(err)?;
        let roundtrip = fs::read(decoded.path()).map_err(err)?;
        if pcm_identity(&original)? != pcm_identity(&roundtrip)? {
            return Err(err("FLAC PCM roundtrip mismatch"));
        }
        self.record(root, &target, &format!("{codec}_flac"), report)?;
        if !keep_wav {
            fs::remove_file(wav).map_err(err)?;
        }
        Ok(target)
    }
    fn encode_mp3(&self, root: &Path, wav: &Path) -> Result<PathBuf, Error> {
        let original = fs::read(wav).map_err(err)?;
        let (channels, rate, pcm) = pcm_identity(&original)?;
        if !matches!(channels, 1 | 2) || pcm.is_empty() {
            return Err(err("MP3 requires nonempty mono/stereo PCM"));
        }
        // The highest bitrate each MPEG version allows (the original updater used 320k).
        let bitrate = match rate {
            32000 | 44100 | 48000 => "320k",
            16000 | 22050 | 24000 => "160k",
            8000 | 11025 | 12000 => "64k",
            _ => return Err(err("MP3 sample rate is unsupported without resampling")),
        };
        let target = wav.with_extension("mp3");
        self.encode_media(
            crate::media_backend::Encoding::Mp3,
            wav,
            &target,
            &[
                "-protocol_whitelist".into(),
                "file,pipe".into(),
                "-i".into(),
                wav.as_os_str().to_owned(),
                "-map".into(),
                "0:a:0".into(),
                "-c:a".into(),
                "libmp3lame".into(),
                "-b:a".into(),
                bitrate.into(),
                target.as_os_str().to_owned(),
            ],
        )?;
        let decoded = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile_in(root)
            .map_err(err)?;
        self.ffmpeg(&[
            "-y".into(),
            "-xerror".into(),
            "-protocol_whitelist".into(),
            "file,pipe".into(),
            "-i".into(),
            target.as_os_str().to_owned(),
            "-map".into(),
            "0:a:0".into(),
            "-c:a".into(),
            "pcm_s16le".into(),
            decoded.path().as_os_str().to_owned(),
        ])?;
        let roundtrip = fs::read(decoded.path()).map_err(err)?;
        let (decoded_channels, decoded_rate, decoded_pcm) = pcm_identity(&roundtrip)?;
        let original_frames = pcm.len() / (usize::from(channels) * 2);
        let decoded_frames = decoded_pcm.len() / (usize::from(decoded_channels) * 2);
        if channels != decoded_channels
            || rate != decoded_rate
            || decoded_pcm.is_empty()
            || original_frames.abs_diff(decoded_frames) > 1152
        {
            return Err(err("MP3 channel/rate/duration verification failed"));
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests;
