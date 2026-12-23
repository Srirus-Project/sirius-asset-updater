//! Independent decode checks of written media files.
use super::validate_wav;
use crate::{
    export::{err, ExportConfig},
    Error,
};
use std::{fs, path::Path};

impl ExportConfig {
    pub(in crate::export) fn check_video_frames(
        &self,
        movie: &Path,
        expected_frames: Option<u64>,
    ) -> Result<(), Error> {
        let progress = tempfile::NamedTempFile::new_in(movie.parent().ok_or(Error::Verification)?)
            .map_err(err)?;
        self.ffmpeg(&[
            "-xerror".into(),
            "-protocol_whitelist".into(),
            "file,pipe".into(),
            "-threads".into(),
            "2".into(),
            "-i".into(),
            movie.as_os_str().to_owned(),
            "-map".into(),
            "0".into(),
            "-progress".into(),
            progress.path().as_os_str().to_owned(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ])?;
        let progress = fs::read_to_string(progress.path()).map_err(err)?;
        let decoded_frames = progress
            .lines()
            .filter_map(|s| s.strip_prefix("frame="))
            .filter_map(|s| s.trim().parse::<u64>().ok())
            .next_back();
        if expected_frames.is_none() || decoded_frames != expected_frames {
            return Err(err(format!("video frame count mismatch: declared {expected_frames:?}, decoded {decoded_frames:?}")));
        }
        Ok(())
    }
    pub(in crate::export) fn media_check(&self, path: &Path) -> Result<(), Error> {
        if path.extension().is_some_and(|e| e == "wav") {
            return validate_wav(&fs::read(path).map_err(err)?);
        }

        self.ffmpeg(&[
            "-xerror".into(),
            "-protocol_whitelist".into(),
            "file,pipe".into(),
            "-threads".into(),
            "2".into(),
            "-i".into(),
            path.as_os_str().to_owned(),
            "-map".into(),
            "0".into(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ])
    }
}
