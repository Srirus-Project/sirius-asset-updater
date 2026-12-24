//! USM movies: masked and plain video attempts, elementary streams, muxing and metadata.
use crate::{
    export::{
        err,
        recorder::{canonical_json, write_json},
        resource::Failure,
        ExportConfig,
    },
    Error,
};
use sirius_asset_admission::stages::Stage;
use sirius_asset_cri::{
    adx::{adx_layout, legacy_adx_stream},
    hca::Hca,
    usm::{demux, Codec},
};
use sirius_asset_journal::report::ResourceReport;
use std::{fs, path::Path};

impl ExportConfig {
    pub(super) fn usm(
        &self,
        bytes: Vec<u8>,
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        report_root: &Path,
    ) -> Result<(), Error> {
        let _stage = self.admission().stage(Stage::Usm)?;
        let start = report.outputs.len();
        // Nothing in a movie tells whether it is masked, but a wrong mask gives data that FFmpeg rejects.
        let reason = match self.usm_decode(&bytes, output, key, true, report, report_root) {
            Err(Failure::Ffmpeg(error)) if error.is_bad_data() => error,
            result => return result.map_err(Error::from),
        };
        report.outputs.truncate(start);
        for entry in fs::read_dir(output).map_err(err)? {
            let entry = entry.map_err(err)?;
            if !entry.file_type().map_err(err)?.is_file() {
                return Err(Error::Io);
            }
            fs::remove_file(entry.path()).map_err(err)?;
        }
        self.usm_decode(&bytes, output, key, false, report, report_root)
            .map_err(|failure| {
                err(format!(
                    "masked video failed ({reason}); unmasked video failed ({})",
                    Error::from(failure)
                ))
            })
    }
    fn usm_decode(
        &self,
        bytes: &[u8],
        output: &Path,
        key: u64,
        masked: bool,
        report: &mut ResourceReport,
        report_root: &Path,
    ) -> Result<(), Failure> {
        let source = {
            let _cpu = self.admission().cpu()?;
            demux(bytes, masked.then_some(key))?
        };
        let mut video = None;
        let mut audio = None;
        for (i, (codec, data)) in source.streams.into_iter().enumerate() {
            if data.len() as u64 > self.max_resource_output_bytes {
                return Err(Error::Size.into());
            }
            match codec {
                Codec::Video(extension) => {
                    if video.is_some() {
                        return Err(err("multiple video streams are unsupported").into());
                    }
                    let target = output.join(format!("{i:05}.{extension}"));
                    fs::write(&target, &data).map_err(err)?;
                    self.record(report_root, &target, "usm_video_stream", report)?;
                    video = Some(target);
                }
                Codec::Adx => {
                    if audio.is_some() {
                        return Err(err("multiple audio streams are unsupported").into());
                    }
                    let target = output.join(format!("{i:05}.wav"));
                    let data = if source.unnamed_audio && masked {
                        legacy_adx_stream(bytes, key)?
                    } else {
                        data
                    };
                    self.adx(&data, &target)?;
                    audio = Some(self.record_audio(report_root, &target, "adx", report)?);
                }
                Codec::Hca => {
                    if audio.is_some() {
                        return Err(err("multiple audio streams are unsupported").into());
                    }
                    let target = output.join(format!("{i:05}.wav"));
                    {
                        let _stage = self.admission().stage(Stage::Hca)?;
                        let _cpu = self.admission().cpu()?;
                        Hca::open(data, key, 0)?
                            .write_wav(&mut fs::File::create(&target).map_err(err)?)?;
                    }
                    self.media().check_file(&target)?;
                    audio = Some(self.record_audio(report_root, &target, "hca", report)?);
                }
                Codec::Unsupported => return Err(err("unsupported USM stream codec").into()),
            }
        }
        let video = video.ok_or_else(|| err("USM contains no video"))?;
        let movie = output.join("movie.mkv");
        self.media()
            .mux_mkv(&video, audio.as_deref(), source.frame_rate, &movie)?;
        self.media().check_video_frames(&movie, source.frames)?;
        self.video_formats(&movie, source.frames, report_root, report)?;
        let target = output.join("usm.json");
        // cridecoder keeps table rows in hash maps: sort keys so equal USMs give equal bytes.
        fs::write(&target, canonical_json(&source.metadata)?).map_err(err)?;
        self.record(report_root, &target, "usm_metadata_json", report)?;
        let target = output.join("container-mask.json");
        write_json(&target, &masked)?;
        let kind = if masked {
            "usm_masked_json"
        } else {
            "usm_plaintext_json"
        };
        self.record(report_root, &target, kind, report)?;
        Ok(())
    }
    pub(super) fn adx(&self, bytes: &[u8], target: &Path) -> Result<(), Failure> {
        let (channels, rate, samples, end) = adx_layout(bytes)?;
        if u64::from(samples) * u64::from(channels) * 2 > self.max_resource_output_bytes {
            return Err(Error::Size.into());
        }
        self.media()
            .decode_adx(&bytes[..end], (channels, rate, samples), target)?;
        Ok(())
    }
}
