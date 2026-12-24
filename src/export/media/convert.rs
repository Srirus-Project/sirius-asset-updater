//! Conversions between media files. Each one checks its result before it reports success.
use super::{
    args,
    backend::{Encoding, Strategy},
    pcm_identity, FfmpegError, Media,
};
use crate::Error;
use sirius_asset_admission::stages::Stage;
use sirius_asset_core::log;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Instant,
};

impl Media<'_> {
    /// Muxes elementary streams into a Matroska file without encoding them again.
    pub(in crate::export) fn mux_mkv(
        &self,
        video: &Path,
        audio: Option<&Path>,
        frame_rate: Option<(i32, i32)>,
        movie: &Path,
    ) -> Result<(), FfmpegError> {
        self.run_to(&args::mkv_mux(video, audio, frame_rate, movie), &[movie])
    }
    /// Writes an MP4 beside the movie, with the same number of frames.
    pub(in crate::export) fn encode_mp4(
        &self,
        movie: &Path,
        expected_frames: Option<u64>,
    ) -> Result<PathBuf, FfmpegError> {
        let target = movie.with_extension("mp4");
        self.encode(Encoding::Mp4, movie, &target, &args::mp4(movie, &target))?;
        self.check_video_frames(&target, expected_frames)?;
        Ok(target)
    }
    /// Writes a FLAC file beside the WAV file and decodes it again, in `scratch`, to the same samples.
    pub(in crate::export) fn encode_flac(
        &self,
        wav: &Path,
        scratch: &Path,
    ) -> Result<PathBuf, FfmpegError> {
        let target = wav.with_extension("flac");
        self.encode(Encoding::Flac, wav, &target, &args::flac(wav, &target))?;
        let decoded = self.decode_to_scratch(&target, false, scratch)?;
        let original = fs::read(wav)?;
        let roundtrip = fs::read(decoded.path())?;
        if pcm_identity(&original)? != pcm_identity(&roundtrip)? {
            return Err(FfmpegError::FlacSamples);
        }
        Ok(target)
    }
    /// Writes an MP3 beside the WAV file and checks that its shape and length survive decoding.
    pub(in crate::export) fn encode_mp3(
        &self,
        wav: &Path,
        scratch: &Path,
    ) -> Result<PathBuf, FfmpegError> {
        let original = fs::read(wav)?;
        let (channels, rate, pcm) = pcm_identity(&original)?;
        if !matches!(channels, 1 | 2) || pcm.is_empty() {
            return Err(FfmpegError::Mp3Channels);
        }
        // The highest bitrate each MPEG version allows (the original updater used 320k).
        let bitrate = match rate {
            32000 | 44100 | 48000 => "320k",
            16000 | 22050 | 24000 => "160k",
            8000 | 11025 | 12000 => "64k",
            _ => return Err(FfmpegError::Mp3Rate),
        };
        let target = wav.with_extension("mp3");
        let command = args::mp3(wav, bitrate, &target);
        self.encode(Encoding::Mp3, wav, &target, &command)?;
        let decoded = self.decode_to_scratch(&target, true, scratch)?;
        let roundtrip = fs::read(decoded.path())?;
        let (decoded_channels, decoded_rate, decoded_pcm) = pcm_identity(&roundtrip)?;
        let original_frames = pcm.len() / (usize::from(channels) * 2);
        let decoded_frames = decoded_pcm.len() / (usize::from(decoded_channels) * 2);
        if channels != decoded_channels
            || rate != decoded_rate
            || decoded_pcm.is_empty()
            || original_frames.abs_diff(decoded_frames) > 1152
        {
            return Err(FfmpegError::Mp3Samples);
        }
        Ok(target)
    }
    /// Decodes ADX data without a trailer to a WAV file with exactly the declared samples.
    ///
    /// FFmpeg's ADX demuxer marks a short final packet corrupt even when it contains complete ADPCM
    /// blocks. The caller validates those blocks first; the decoded PCM length is verified here
    /// instead of discarding that packet.
    pub(in crate::export) fn decode_adx(
        &self,
        adx: &[u8],
        (channels, rate, samples): (u8, u32, u32),
        target: &Path,
    ) -> Result<(), FfmpegError> {
        let mut source = tempfile::Builder::new()
            .suffix(".adx")
            .tempfile_in(target.parent().ok_or(Error::Io)?)?;
        source.write_all(adx)?;
        self.run_to(&args::decode_adx(source.path(), samples, target), &[target])?;
        let wav = fs::read(target)?;
        let (wav_channels, wav_rate, pcm) = pcm_identity(&wav)?;
        if (wav_channels, wav_rate) != (u16::from(channels), rate)
            || pcm.len() as u64 != u64::from(samples) * u64::from(channels) * 2
        {
            return Err(FfmpegError::AdxSamples);
        }
        Ok(())
    }
    fn decode_to_scratch(
        &self,
        source: &Path,
        strict: bool,
        scratch: &Path,
    ) -> Result<tempfile::NamedTempFile, FfmpegError> {
        let decoded = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile_in(scratch)?;
        self.run(&args::decode_pcm(source, strict, decoded.path()))?;
        Ok(decoded)
    }
    /// Encodes with the configured strategy. `command` is the same conversion for the FFmpeg program.
    pub(super) fn encode(
        &self,
        encoding: Encoding,
        input: &Path,
        output: &Path,
        command: &[std::ffi::OsString],
    ) -> Result<(), FfmpegError> {
        let deadline = Instant::now() + self.timeout;
        self.admission.check_cancelled()?;
        let stage = match encoding {
            Encoding::Flac | Encoding::Mp3 => Stage::AudioEncode,
            Encoding::Mp4 => Stage::VideoEncode,
        };
        // Keep this slot across an Auto fallback; all admission and attempts share one deadline.
        let _encoding = self.admission.stage_until(stage, deadline)?;
        if self.strategy == Strategy::Cli {
            return self.run_until(command, deadline, &[output]);
        }
        self.strategy.validate()?;
        match fs::symlink_metadata(output) {
            Ok(_) => return Err(Error::Config.into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        #[cfg(feature = "media-ffi")]
        if self.encode_with_libraries(encoding, input, output, deadline)? {
            return Ok(());
        }
        #[cfg(not(feature = "media-ffi"))]
        let _ = input;
        self.counters.fallbacks.fetch_add(1, Ordering::Relaxed);
        tracing::warn!(
            target: log::EXPORT,
            stage = "media_cli_fallback",
            "Media encoding fell back to CLI"
        );
        self.run_until(command, deadline, &[output])
    }
    /// Returns `false` when the program should try instead; no output is left then.
    #[cfg(feature = "media-ffi")]
    fn encode_with_libraries(
        &self,
        encoding: Encoding,
        input: &Path,
        output: &Path,
        deadline: Instant,
    ) -> Result<bool, FfmpegError> {
        use sirius_asset_media::ffi::{self, MediaError};
        let result = {
            let _permit = self.admission.media_until(deadline)?;
            let _cpu = self.admission.cpu_until(deadline)?;
            ffi::controlled(self.admission.cancel.clone(), deadline, || match encoding {
                Encoding::Flac => ffi::convert_wav_to_flac(input, output),
                Encoding::Mp3 => ffi::convert_wav_to_mp3(input, output),
                Encoding::Mp4 => ffi::convert_video_to_mp4(input, output),
            })
        };
        let Err(error) = result else {
            self.counters
                .ffi_conversions
                .fetch_add(1, Ordering::Relaxed);
            return Ok(true);
        };
        match fs::remove_file(output) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        match error {
            MediaError::Cancelled => Err(Error::Cancelled.into()),
            MediaError::Timeout => Err(FfmpegError::LibraryTimeout),
            _ if self.strategy == Strategy::Ffi => Err(FfmpegError::Library),
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests;
