//! Independent decode checks of written media files.
use super::{args, validate_wav, FfmpegError, Media};
use crate::Error;
use std::{fs, path::Path};

impl Media<'_> {
    /// Decodes a movie completely and compares the number of frames with the declared one.
    pub(in crate::export) fn check_video_frames(
        &self,
        movie: &Path,
        expected_frames: Option<u64>,
    ) -> Result<(), FfmpegError> {
        let progress = tempfile::NamedTempFile::new_in(movie.parent().ok_or(Error::Verification)?)?;
        self.run(&args::decode_only(movie, Some(progress.path())))?;
        let progress = fs::read_to_string(progress.path())?;
        let decoded_frames = progress
            .lines()
            .filter_map(|s| s.strip_prefix("frame="))
            .filter_map(|s| s.trim().parse::<u64>().ok())
            .next_back();
        if expected_frames.is_none() || decoded_frames != expected_frames {
            return Err(FfmpegError::FrameCount {
                declared: expected_frames,
                decoded: decoded_frames,
            });
        }
        Ok(())
    }
    /// Decodes a file completely; a WAV file is checked without FFmpeg.
    pub(in crate::export) fn check_file(&self, path: &Path) -> Result<(), FfmpegError> {
        if path.extension().is_some_and(|e| e == "wav") {
            return validate_wav(&fs::read(path)?);
        }
        self.run(&args::decode_only(path, None))
    }
}
