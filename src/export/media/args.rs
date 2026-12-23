//! FFmpeg argument lists.
use std::path::Path;

/// Stream-copy mux of a USM's elementary streams into Matroska. `+bitexact` keeps the muxer from
/// writing the current date and a random segment UID, so the same streams always give the same
/// file (stable-layout publications compare bytes).
pub(in crate::export) fn mkv_mux_args(
    video: &Path,
    audio: Option<&Path>,
    frame_rate: Option<(i32, i32)>,
    movie: &Path,
) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec![
        "-fflags".into(),
        "+genpts+bitexact".into(),
        "-protocol_whitelist".into(),
        "file,pipe".into(),
    ];
    if let Some((num, den)) = frame_rate {
        args.extend(["-r".into(), format!("{num}/{den}").into()]);
    }
    args.extend(["-i".into(), video.as_os_str().to_owned()]);
    if let Some(audio) = audio {
        args.extend([
            "-i".into(),
            audio.as_os_str().to_owned(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
        ]);
    } else {
        args.extend(["-map".into(), "0:v:0".into()]);
    }
    args.extend([
        "-c".into(),
        "copy".into(),
        "-flags".into(),
        "+bitexact".into(),
        "-fflags".into(),
        "+bitexact".into(),
        movie.as_os_str().to_owned(),
    ]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::ExportConfig;
    use std::fs;
    #[test]
    #[ignore = "requires SIRIUS_TEST_FFMPEG pointing to a local FFmpeg executable"]
    fn real_ffmpeg_usm_mux_is_bit_exact() {
        let directory = tempfile::tempdir().unwrap();
        let cfg: ExportConfig = yaml_serde::from_str(&format!(
            "input: unused\noutput: unused\ncri_key_env: UNUSED\nffmpeg: {}\n",
            std::env::var("SIRIUS_TEST_FFMPEG").unwrap()
        ))
        .unwrap();
        let video = directory.path().join("v.m2v");
        let audio = directory.path().join("a.wav");
        cfg.ffmpeg(&[
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "testsrc2=size=32x32:rate=25:duration=0.4".into(),
            "-c:v".into(),
            "mpeg2video".into(),
            "-f".into(),
            "mpeg2video".into(),
            video.as_os_str().to_owned(),
        ])
        .unwrap();
        cfg.ffmpeg(&[
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=48000:duration=0.4".into(),
            audio.as_os_str().to_owned(),
        ])
        .unwrap();
        let mut outputs = Vec::new();
        for n in 0..2 {
            let movie = directory.path().join(format!("movie{n}.mkv"));
            let args = mkv_mux_args(&video, Some(&audio), Some((25, 1)), &movie);
            cfg.ffmpeg_to(&args, &[&movie]).unwrap();
            outputs.push(fs::read(&movie).unwrap());
            // Matroska's DateUTC has one-second resolution.
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
        assert!(!outputs[0].is_empty());
        assert_eq!(outputs[0], outputs[1]);
    }
}
