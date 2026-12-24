//! Video renditions of one muxed movie.
use super::Failure;
use crate::{err, Exporter};
use sirius_asset_journal::report::ResourceReport;
use std::{fs, path::Path};

impl Exporter {
    pub(super) fn video_formats(
        &self,
        movie: &Path,
        expected_frames: Option<u64>,
        root: &Path,
        report: &mut ResourceReport,
    ) -> Result<(), Failure> {
        if let Some(crf) = self.config.video.mp4_crf() {
            let mp4 = self.media().encode_mp4(movie, crf, expected_frames)?;
            self.record(root, &mp4, "usm_mp4", report)?;
        }
        if self.config.video.has_mkv() {
            self.record(root, movie, "usm_mkv", report)?;
        } else {
            fs::remove_file(movie).map_err(err)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
