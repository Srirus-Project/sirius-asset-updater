use super::*;
use crate::tests::Setup;
use std::fs;

fn text(args: Vec<OsString>) -> String {
    args.iter()
        .map(|arg| arg.to_str().unwrap())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cached and published media were made with these arguments. Another list means other files, which
/// needs a new cache identity as well.
#[test]
fn ffmpeg_commands_are_unchanged() {
    let (input, output) = (Path::new("in"), Path::new("out"));
    let local = "-protocol_whitelist file,pipe";
    assert_eq!(
        text(flac(input, output)),
        format!("{local} -i in -map 0:a:0 -c:a flac -compression_level 12 out")
    );
    assert_eq!(
        text(mp3(input, "160k", output)),
        format!("{local} -i in -map 0:a:0 -c:a libmp3lame -b:a 160k out")
    );
    for crf in [18, 1, 51] {
        assert_eq!(
            text(mp4(input, crf, output)),
            format!(
                "{local} -i in -map 0:v:0 -map 0:a:0? -c:v libx264 -preset medium -crf {crf} \
                 -pix_fmt yuv420p -threads 2 -fps_mode passthrough -c:a aac -b:a 192k \
                 -movflags +faststart out"
            )
        );
    }
    assert_eq!(
        text(decode_adx(input, 128, output)),
        format!(
            "{local} -err_detect explode -i in -map 0:a:0 -af atrim=end_sample=128 \
             -c:a pcm_s16le out"
        )
    );
    for (strict, flag) in [(false, ""), (true, "-xerror ")] {
        assert_eq!(
            text(decode_pcm(input, strict, output)),
            format!("-y {flag}{local} -i in -map 0:a:0 -c:a pcm_s16le out")
        );
    }
    for (progress, option) in [(None, ""), (Some(output), "-progress out ")] {
        assert_eq!(
            text(decode_only(input, progress)),
            format!("-xerror {local} -threads 2 -i in -map 0 {option}-f null -")
        );
    }
    assert_eq!(
        text(mkv_mux(input, None, None, output)),
        format!(
            "-fflags +genpts+bitexact {local} -i in -map 0:v:0 -c copy -flags +bitexact \
             -fflags +bitexact out"
        )
    );
    assert_eq!(
        text(mkv_mux(
            input,
            Some(Path::new("wav")),
            Some((30000, 1001)),
            output
        )),
        format!(
            "-fflags +genpts+bitexact {local} -r 30000/1001 -i in -i wav -map 0:v:0 -map 1:a:0 \
             -c copy -flags +bitexact -fflags +bitexact out"
        )
    );
}

#[test]
fn usm_outputs_are_reproducible_inputs() {
    let args: Vec<String> = mkv_mux(
        Path::new("v.m2v"),
        Some(Path::new("a.wav")),
        Some((30000, 1001)),
        Path::new("movie.mkv"),
    )
    .into_iter()
    .map(|a| a.to_string_lossy().into_owned())
    .collect();
    // The output side (after the inputs, before the file) is bit-exact.
    let output = args.iter().rposition(|a| a == "-i").unwrap();
    let tail = &args[output..];
    assert!(tail
        .windows(2)
        .any(|w| w[0] == "-fflags" && w[1] == "+bitexact"));
    assert!(tail.windows(2).any(|w| w[0] == "-c" && w[1] == "copy"));
    assert_eq!(args.last().map(String::as_str), Some("movie.mkv"));
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG pointing to a local FFmpeg executable"]
fn real_ffmpeg_usm_mux_is_bit_exact() {
    let directory = tempfile::tempdir().unwrap();
    let cfg = Setup::real();
    let video = directory.path().join("v.m2v");
    let audio = directory.path().join("a.wav");
    cfg.media()
        .run(&[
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
    cfg.media()
        .run(&[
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
        cfg.media()
            .mux_mkv(&video, Some(&audio), Some((25, 1)), &movie)
            .unwrap();
        outputs.push(fs::read(&movie).unwrap());
        // Matroska's DateUTC has one-second resolution.
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }
    assert!(!outputs[0].is_empty());
    assert_eq!(outputs[0], outputs[1]);
}
