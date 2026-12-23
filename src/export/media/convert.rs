//! Encoder selection: the FFI backend, its CLI fallback and the shared deadline.
use crate::{
    export::{err, ExportConfig},
    Error,
};
use std::{fs, path::Path};

impl ExportConfig {
    pub(in crate::export) fn encode_media(
        &self,
        encoding: crate::media_backend::Encoding,
        input: &Path,
        output: &Path,
        cli_args: &[std::ffi::OsString],
    ) -> Result<(), Error> {
        use crate::media_backend::Backend;
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_secs(self.media_timeout_seconds);
        if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let stage = match encoding {
            crate::media_backend::Encoding::Flac | crate::media_backend::Encoding::Mp3 => {
                crate::stage_limits::Stage::AudioEncode
            }
            crate::media_backend::Encoding::Mp4 => crate::stage_limits::Stage::VideoEncode,
        };
        // Keep this slot across an Auto fallback; all admission and attempts share one deadline.
        let _encoding = self.stage_gates.acquire_until(
            &self.effective_stage_limits()?,
            stage,
            &self.cancel,
            deadline,
        )?;
        if self.media_backend == Backend::Cli {
            return self.ffmpeg_deadline(cli_args, deadline, &[output]);
        }
        self.media_backend.validate()?;
        match fs::symlink_metadata(output) {
            Ok(_) => return Err(Error::Config),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(err(error)),
        }
        #[cfg(feature = "media-ffi")]
        {
            let result = {
                let _permit = self.acquire_media(deadline)?;
                let _cpu = self.acquire_cpu(deadline)?;
                crate::media_ffi::controlled(self.cancel.clone(), deadline, || match encoding {
                    crate::media_backend::Encoding::Flac => {
                        crate::media_ffi::convert_wav_to_flac(input, output)
                    }
                    crate::media_backend::Encoding::Mp3 => {
                        crate::media_ffi::convert_wav_to_mp3(input, output)
                    }
                    crate::media_backend::Encoding::Mp4 => {
                        crate::media_ffi::convert_video_to_mp4(input, output)
                    }
                })
            };
            match result {
                Ok(()) => {
                    self.ffi_conversions
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return Ok(());
                }
                Err(error) => {
                    match fs::remove_file(output) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(err(e)),
                    }
                    match error {
                        crate::media_ffi::MediaError::Cancelled => return Err(Error::Cancelled),
                        crate::media_ffi::MediaError::Timeout => {
                            return Err(err("media conversion timed out"))
                        }
                        _ if self.media_backend == Backend::Ffi => {
                            return Err(err("FFI media conversion failed"))
                        }
                        _ => {}
                    }
                }
            }
        }
        #[cfg(not(feature = "media-ffi"))]
        let _ = (encoding, input);
        self.media_fallbacks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::warn!(
            target: "sirius_asset_updater::export",
            stage = "media_cli_fallback",
            "Media encoding fell back to CLI"
        );
        self.ffmpeg_deadline(cli_args, deadline, &[output])
    }
}

#[cfg(test)]
mod tests;
