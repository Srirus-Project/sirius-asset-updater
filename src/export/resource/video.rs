//! Video renditions of one muxed movie.
use super::Failure;
use crate::export::{err, ExportConfig};
use sirius_asset_journal::report::ResourceReport;
use std::{fs, path::Path};

impl ExportConfig {
    pub(super) fn video_formats(
        &self,
        movie: &Path,
        expected_frames: Option<u64>,
        root: &Path,
        report: &mut ResourceReport,
    ) -> Result<(), Failure> {
        use sirius_asset_journal::options::VideoExport;
        if matches!(self.video, VideoExport::Mp4 | VideoExport::MkvAndMp4) {
            let mp4 = self.media().encode_mp4(movie, expected_frames)?;
            self.record(root, &mp4, "usm_mp4", report)?;
        }
        if matches!(self.video, VideoExport::Mkv | VideoExport::MkvAndMp4) {
            self.record(root, movie, "usm_mkv", report)?;
        } else {
            fs::remove_file(movie).map_err(err)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
