//! Video renditions of one muxed movie.
use crate::{
    export::{err, ExportConfig, ResourceReport},
    Error,
};
use std::{fs, path::Path};

impl ExportConfig {
    pub(in crate::export) fn video_formats(
        &self,
        movie: &Path,
        expected_frames: Option<u64>,
        root: &Path,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        use crate::export_options::VideoExport;
        if matches!(self.video, VideoExport::Mp4 | VideoExport::MkvAndMp4) {
            let mp4 = movie.with_extension("mp4");
            self.encode_media(
                crate::media_backend::Encoding::Mp4,
                movie,
                &mp4,
                &[
                    "-protocol_whitelist".into(),
                    "file,pipe".into(),
                    "-i".into(),
                    movie.as_os_str().to_owned(),
                    "-map".into(),
                    "0:v:0".into(),
                    "-map".into(),
                    "0:a:0?".into(),
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "medium".into(),
                    "-crf".into(),
                    "18".into(),
                    "-pix_fmt".into(),
                    "yuv420p".into(),
                    "-threads".into(),
                    "2".into(),
                    "-fps_mode".into(),
                    "passthrough".into(),
                    "-c:a".into(),
                    "aac".into(),
                    "-b:a".into(),
                    "192k".into(),
                    "-movflags".into(),
                    "+faststart".into(),
                    mp4.as_os_str().to_owned(),
                ],
            )?;
            self.check_video_frames(&mp4, expected_frames)?;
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
