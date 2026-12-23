//! USM movies: masked and plain video attempts, elementary streams, muxing and metadata.
use crate::{
    export::{
        cri::{adx_layout, legacy_adx_stream, UsmKey},
        err,
        media::{mkv_mux_args, validate_wav},
        recorder::{canonical_json, write_json},
        ExportConfig, ResourceReport,
    },
    Error,
};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};

impl ExportConfig {
    pub(super) fn usm(
        &self,
        bytes: Vec<u8>,
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        report_root: &Path,
    ) -> Result<(), Error> {
        let _stage = self.stage_gates.acquire(
            &self.effective_stage_limits()?,
            crate::stage_limits::Stage::Usm,
            &self.cancel,
        )?;
        let start = report.outputs.len();
        match self.usm_decode(
            &bytes,
            output,
            UsmKey {
                value: key,
                masked: true,
            },
            report,
            report_root,
        ) {
            Ok(()) => Ok(()),
            Err(Error::Export(reason))
                if reason.starts_with("media decode:")
                    || reason.starts_with("video frame count") =>
            {
                report.outputs.truncate(start);
                for entry in fs::read_dir(output).map_err(err)? {
                    let entry = entry.map_err(err)?;
                    if !entry.file_type().map_err(err)?.is_file() {
                        return Err(Error::Io);
                    }
                    fs::remove_file(entry.path()).map_err(err)?;
                }
                self.usm_decode(
                    &bytes,
                    output,
                    UsmKey {
                        value: key,
                        masked: false,
                    },
                    report,
                    report_root,
                )
                .map_err(|error| {
                    err(format!(
                        "masked video failed ({reason}); unmasked video failed ({error})"
                    ))
                })
            }
            Err(error) => Err(error),
        }
    }
    fn usm_decode(
        &self,
        bytes: &[u8],
        output: &Path,
        crypto: UsmKey,
        report: &mut ResourceReport,
        report_root: &Path,
    ) -> Result<(), Error> {
        let cpu = self.acquire_cpu(self.cpu_deadline())?;
        let metadata = cridecoder::usm::read_metadata(Cursor::new(bytes), b"movie").map_err(err)?;
        let metadata_json = sonic_rs::to_vec(&metadata).map_err(err)?;
        let value: sonic_rs::Value = sonic_rs::from_slice(&metadata_json).map_err(err)?;
        let mut expected_frames = None;
        let mut legacy_adx = false;
        if let Some(sections) = value.get("sections").and_then(|v| v.as_array()) {
            for section in sections {
                if let Some(rows) = section
                    .get("data")
                    .and_then(|v| v.get("rows"))
                    .and_then(|v| v.as_array())
                {
                    for row in rows {
                        if section.get("kind").and_then(|v| v.as_str()) == Some("audio_header")
                            && row.get("audio_codec").is_none()
                        {
                            legacy_adx = true;
                        }
                        if let Some(frames) = row.get("total_frames").and_then(|v| v.as_u64()) {
                            expected_frames = Some(frames);
                        }
                    }
                }
            }
        }
        let streams = cridecoder::extract_usm_to_memory(
            Cursor::new(bytes),
            b"movie",
            crypto.masked.then_some(crypto.value),
            true,
        )
        .map_err(err)?;
        drop(cpu);
        let mut video = None;
        let mut audio = None;
        for (i, stream) in streams.into_iter().enumerate() {
            if stream.data.len() as u64 > self.max_resource_output_bytes {
                return Err(Error::Size);
            }
            match stream.extension.as_str() {
                "ivf" | "m2v" => {
                    if video.is_some() {
                        return Err(err("multiple video streams are unsupported"));
                    }
                    let target = output.join(format!("{i:05}.{}", stream.extension));
                    fs::write(&target, &stream.data).map_err(err)?;
                    self.record(report_root, &target, "usm_video_stream", report)?;
                    video = Some(target);
                }
                "adx" => {
                    if audio.is_some() {
                        return Err(err("multiple audio streams are unsupported"));
                    }
                    let target = output.join(format!("{i:05}.wav"));
                    // cridecoder 0.3.5 defaults missing audio_codec to ADX,
                    // but only unmasks explicit codec 2. Older headers omit it.
                    let legacy;
                    let data = if legacy_adx && crypto.masked {
                        legacy = legacy_adx_stream(bytes, crypto.value)?;
                        &legacy
                    } else {
                        &stream.data
                    };
                    self.adx(data, &target)?;
                    audio = Some(self.record_audio(report_root, &target, "adx", report)?);
                }
                "hca" => {
                    if audio.is_some() {
                        return Err(err("multiple audio streams are unsupported"));
                    }
                    let target = output.join(format!("{i:05}.wav"));
                    let hca_stage = self.stage_gates.acquire(
                        &self.effective_stage_limits()?,
                        crate::stage_limits::Stage::Hca,
                        &self.cancel,
                    )?;
                    let cpu = self.acquire_cpu(self.cpu_deadline())?;
                    let mut decoder = cridecoder::HcaDecoder::from_reader(Cursor::new(stream.data))
                        .map_err(err)?;
                    decoder.set_encryption_key(crypto.value, 0);
                    decoder
                        .decode_to_wav(&mut fs::File::create(&target).map_err(err)?)
                        .map_err(err)?;
                    drop(cpu);
                    drop(hca_stage);
                    self.media_check(&target)?;
                    audio = Some(self.record_audio(report_root, &target, "hca", report)?);
                }
                _ => return Err(err("unsupported USM stream codec")),
            }
        }
        let video = video.ok_or_else(|| err("USM contains no video"))?;
        let movie = output.join("movie.mkv");
        let args = mkv_mux_args(
            &video,
            audio.as_deref(),
            metadata.video_frame_rate(),
            &movie,
        );
        self.ffmpeg_to(&args, &[&movie])?;
        self.check_video_frames(&movie, expected_frames)?;
        self.video_formats(&movie, expected_frames, report_root, report)?;
        let target = output.join("usm.json");
        // cridecoder keeps table rows in hash maps: sort keys so equal USMs give equal bytes.
        fs::write(&target, canonical_json(&value)?).map_err(err)?;
        self.record(report_root, &target, "usm_metadata_json", report)?;
        let target = output.join("container-mask.json");
        write_json(&target, &crypto.masked)?;
        self.record(
            report_root,
            &target,
            if crypto.masked {
                "usm_masked_json"
            } else {
                "usm_plaintext_json"
            },
            report,
        )?;
        Ok(())
    }
    pub(super) fn adx(&self, bytes: &[u8], target: &Path) -> Result<(), Error> {
        let (channels, rate, samples, end) = adx_layout(bytes)?;
        let wav_bytes = samples as u64 * channels as u64 * 2;
        if wav_bytes > self.max_resource_output_bytes {
            return Err(Error::Size);
        }
        // FFmpeg's ADX demuxer marks a short final packet corrupt even when it
        // contains complete ADPCM blocks. Validate those blocks first and
        // verify exact decoded PCM length instead of discarding that packet.
        let mut source = tempfile::Builder::new()
            .suffix(".adx")
            .tempfile_in(target.parent().ok_or(Error::Io)?)
            .map_err(err)?;
        source.write_all(&bytes[..end]).map_err(err)?;
        self.ffmpeg_to(
            &[
                "-protocol_whitelist".into(),
                "file,pipe".into(),
                "-err_detect".into(),
                "explode".into(),
                "-i".into(),
                source.path().as_os_str().to_owned(),
                "-map".into(),
                "0:a:0".into(),
                "-af".into(),
                format!("atrim=end_sample={samples}").into(),
                "-c:a".into(),
                "pcm_s16le".into(),
                target.as_os_str().to_owned(),
            ],
            &[target],
        )?;
        let wav = fs::read(target).map_err(err)?;
        validate_wav(&wav)?;
        let mut pos = 12;
        let mut actual = 0;
        let mut format = None;
        while pos + 8 <= wav.len() {
            let len = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().unwrap()) as usize;
            if &wav[pos..pos + 4] == b"data" {
                actual = len as u64;
            }
            if &wav[pos..pos + 4] == b"fmt " {
                format = Some((
                    u16::from_le_bytes(wav[pos + 10..pos + 12].try_into().unwrap()),
                    u32::from_le_bytes(wav[pos + 12..pos + 16].try_into().unwrap()),
                ));
            }
            pos += 8 + len + len % 2;
        }
        if actual != wav_bytes || format != Some((channels as u16, rate)) {
            return Err(err("ADX decoded PCM length or format mismatch"));
        }
        Ok(())
    }
}
