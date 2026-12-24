use super::*;
use crate::tests::Setup;
#[cfg(unix)]
use crate::tests::{program, wav};
#[cfg(feature = "media-ffi")]
use std::process::Command;

#[test]
fn media_backend_config_is_explicit_and_cancel_does_not_fallback() {
    assert!(Strategy::Cli.validate().is_ok());
    assert!(Strategy::Auto.validate().is_ok());
    assert_eq!(
        Strategy::Ffi.validate().is_ok(),
        cfg!(feature = "media-ffi")
    );
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = Setup::new("unused");
    cfg.strategy = Strategy::Auto;
    cfg.limits
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        cfg.media().encode(
            Encoding::Flac,
            &directory.path().join("in.wav"),
            &directory.path().join("out.flac"),
            &[]
        ),
        Err(FfmpegError::Other(Error::Cancelled))
    ));
    assert_eq!(
        cfg.counters
            .fallbacks
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
}

#[cfg(feature = "media-ffi")]
#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG and ffprobe for real timing fallback verification"]
fn auto_video_timing_fallback_cleans_partial_output_and_matches_cli() {
    use std::sync::atomic::Ordering;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = Setup::real();
    let ffprobe = cfg.ffmpeg.with_file_name(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    for (name, filter) in [
        ("mpeg-pcm", "null"),
        ("offset", "setpts=PTS+2/TB"),
        ("variable", "setpts=if(lt(N\\,4)\\,N\\,2*N-4)/(25*TB)"),
    ] {
        let source = directory.path().join(format!("{name}.mkv"));
        cfg.media()
            .run(&[
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "testsrc2=size=16x16:rate=25:duration=0.48".into(),
                "-vf".into(),
                filter.into(),
                "-fps_mode".into(),
                "passthrough".into(),
                "-c:v".into(),
                "ffv1".into(),
                source.as_os_str().to_owned(),
            ])
            .unwrap();
        if name == "mpeg-pcm" {
            fs::remove_file(&source).unwrap();
            let elementary = directory.path().join("source.m2v");
            cfg.media()
                .run(&[
                    "-f".into(),
                    "lavfi".into(),
                    "-i".into(),
                    "testsrc2=size=16x16:rate=25:duration=0.48".into(),
                    "-c:v".into(),
                    "mpeg2video".into(),
                    elementary.as_os_str().to_owned(),
                ])
                .unwrap();
            cfg.media()
                .run(&[
                    "-fflags".into(),
                    "+genpts".into(),
                    "-r".into(),
                    "25".into(),
                    "-i".into(),
                    elementary.as_os_str().to_owned(),
                    "-f".into(),
                    "lavfi".into(),
                    "-i".into(),
                    "sine=sample_rate=44100:duration=0.48".into(),
                    "-c:v".into(),
                    "copy".into(),
                    "-c:a".into(),
                    "pcm_s16le".into(),
                    "-t".into(),
                    "0.48".into(),
                    source.as_os_str().to_owned(),
                ])
                .unwrap();
        }
        let original = fs::read(&source).unwrap();
        let output = directory.path().join(format!("{name}.mp4"));
        let baseline = directory.path().join(format!("{name}-cli.mp4"));
        let args = |target: &Path| {
            vec![
                "-i".into(),
                source.as_os_str().to_owned(),
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "medium".into(),
                "-crf".into(),
                "18".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-movflags".into(),
                "+faststart".into(),
                target.as_os_str().to_owned(),
            ]
        };
        cfg.strategy = Strategy::Ffi;
        assert!(cfg
            .media()
            .encode(Encoding::Mp4, &source, &output, &args(&output))
            .is_err());
        assert!(!output.exists(), "failed FFI must remove partial output");
        assert_eq!(cfg.counters.fallbacks.load(Ordering::Relaxed), 0);
        cfg.strategy = Strategy::Auto;
        cfg.media()
            .encode(Encoding::Mp4, &source, &output, &args(&output))
            .unwrap();
        assert_eq!(cfg.counters.fallbacks.swap(0, Ordering::Relaxed), 1);
        assert_eq!(cfg.counters.ffi_conversions.load(Ordering::Relaxed), 0);
        cfg.media().run(&args(&baseline)).unwrap();
        let frames = |path: &Path| {
            let probe = Command::new(&ffprobe)
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "frame=media_type,best_effort_timestamp_time,pkt_duration_time",
                    "-of",
                    "csv",
                ])
                .arg(path)
                .output()
                .unwrap();
            assert!(probe.status.success());
            assert!(!probe.stdout.is_empty());
            probe.stdout
        };
        assert_eq!(frames(&output), frames(&baseline));
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}

#[cfg(unix)]
#[test]
fn encoder_stage_deadlines_prevent_spawn_and_recover_without_cross_stage_blocking() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let mut cfg = Setup::new(root.path().join("encoder"));
    cfg.limits.stage_limits.auto_tune = true;
    cfg.limits.detected_cpus = 2;
    cfg.limits.cpu.budget_ratio = 0.5;
    cfg.limits.stage_limits.audio_encode = Some(64);
    cfg.limits.stage_limits.video_encode = Some(64);
    cfg.timeout = std::time::Duration::from_secs(1);
    fs::write(
        &cfg.ffmpeg,
        "#!/bin/sh\nfor target do :; done\nprintf started > \"$target\"\n",
    )
    .unwrap();
    fs::set_permissions(&cfg.ffmpeg, fs::Permissions::from_mode(0o700)).unwrap();
    let marker = root.path().join("started");
    let input = root.path().join("input");
    let output = root.path().join("output");
    for (encoding, stage) in [
        (Encoding::Flac, Stage::AudioEncode),
        (Encoding::Mp3, Stage::AudioEncode),
        (Encoding::Mp4, Stage::VideoEncode),
    ] {
        cfg.timeout = std::time::Duration::from_secs(1);
        let permit = cfg.limits.admission().stage(stage).unwrap();
        let started = std::time::Instant::now();
        assert!(cfg
            .media()
            .encode(
                encoding,
                &input,
                &output,
                &[marker.clone().into_os_string()]
            )
            .is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        assert!(!marker.exists());
        cfg.timeout = std::time::Duration::from_secs(5);
        let other = if matches!(stage, Stage::AudioEncode) {
            Encoding::Mp4
        } else {
            Encoding::Flac
        };
        cfg.media()
            .encode(other, &input, &output, &[marker.clone().into_os_string()])
            .unwrap();
        fs::remove_file(&marker).unwrap();
        cfg.limits
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(
            cfg.media().encode(
                encoding,
                &input,
                &output,
                &[marker.clone().into_os_string()]
            ),
            Err(FfmpegError::Other(Error::Cancelled))
        ));
        assert!(!marker.exists());
        cfg.limits
            .cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        drop(permit);
        cfg.media()
            .encode(
                encoding,
                &input,
                &output,
                &[marker.clone().into_os_string()],
            )
            .unwrap();
        fs::remove_file(&marker).unwrap();
    }
}

/// Stands for FFmpeg: writes down its command line, counts eight frames and gives every WAV file the
/// contents of `sound`.
#[cfg(unix)]
fn recorder(root: &Path) -> Setup {
    Setup::new(program(
        root,
        &format!(
            "echo \"$*\" >> '{0}/commands'\n\
             for argument do\n\
             [ \"$last\" = -progress ] && echo frame=8 > \"$argument\"\n\
             last=$argument\n\
             done\n\
             case $target in\n\
             -) ;;\n\
             *.wav) cp '{0}/sound' \"$target\" ;;\n\
             *) echo made > \"$target\" ;;\n\
             esac",
            root.display()
        ),
    ))
}

/// The command lines since the last call, without the directory and the random part of file names.
#[cfg(unix)]
fn commands(root: &Path) -> Vec<String> {
    let log = root.join("commands");
    let lines = fs::read_to_string(&log).unwrap_or_default();
    let _ = fs::remove_file(log);
    let name = |argument: &str| match argument.split_once(".tmp") {
        Some((directory, name)) => format!("{directory}TMP{}", &name[6..]),
        None => argument.into(),
    };
    lines
        .replace(&format!("{}/", root.display()), "")
        .lines()
        .map(|line| line.split(' ').map(name).collect::<Vec<_>>().join(" "))
        .collect()
}

/// These are the command lines of v1.2.9, which made the media that are cached and published today.
#[cfg(unix)]
#[test]
fn operations_run_their_commands_and_check_what_they_wrote() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = |name: &str| root.join(name);
    let ran = |expected: &[&str]| {
        let expected: Vec<_> = expected
            .iter()
            .map(|line| line.replace("LOCAL", "-protocol_whitelist file,pipe"))
            .map(|line| format!("-v error -nostdin {line}"))
            .collect();
        assert_eq!(commands(root), expected);
    };
    let sound = |rate: u32| {
        let bytes = wav(2, rate, &[7; 32]);
        fs::write(path("sound"), &bytes).unwrap();
        fs::write(path("sound.wav"), bytes).unwrap();
    };
    let cfg = recorder(root);
    let media = cfg.media();
    let scratch = path("scratch");
    fs::create_dir(&scratch).unwrap();

    let movie = path("movie.mkv");
    let audio = path("a.wav");
    media
        .mux_mkv(&path("v.m2v"), Some(&audio), Some((30000, 1001)), &movie)
        .unwrap();
    ran(&[
        "-fflags +genpts+bitexact LOCAL -r 30000/1001 -i v.m2v -i a.wav -map 0:v:0 -map 1:a:0 \
         -c copy -flags +bitexact -fflags +bitexact movie.mkv",
    ]);
    assert_eq!(
        media.encode_mp4(&movie, Some(8)).unwrap(),
        path("movie.mp4")
    );
    ran(&[
        "LOCAL -i movie.mkv -map 0:v:0 -map 0:a:0? -c:v libx264 -preset medium -crf 18 \
         -pix_fmt yuv420p -threads 2 -fps_mode passthrough -c:a aac -b:a 192k \
         -movflags +faststart movie.mp4",
        "-xerror LOCAL -threads 2 -i movie.mp4 -map 0 -progress TMP -f null -",
    ]);

    sound(44_100);
    let source = path("sound.wav");
    assert_eq!(
        media.encode_flac(&source, &scratch).unwrap(),
        path("sound.flac")
    );
    ran(&[
        "LOCAL -i sound.wav -map 0:a:0 -c:a flac -compression_level 12 sound.flac",
        "-y LOCAL -i sound.flac -map 0:a:0 -c:a pcm_s16le scratch/TMP.wav",
    ]);
    for (bitrate, rates) in [
        ("320k", [32_000, 44_100, 48_000]),
        ("160k", [16_000, 22_050, 24_000]),
        ("64k", [8_000, 11_025, 12_000]),
    ] {
        for rate in rates {
            sound(rate);
            assert_eq!(
                media.encode_mp3(&source, &scratch).unwrap(),
                path("sound.mp3")
            );
            ran(&[
                &format!("LOCAL -i sound.wav -map 0:a:0 -c:a libmp3lame -b:a {bitrate} sound.mp3"),
                "-y -xerror LOCAL -i sound.mp3 -map 0:a:0 -c:a pcm_s16le scratch/TMP.wav",
            ]);
        }
    }
    sound(48_000);
    media
        .decode_adx(b"adx", (2, 48_000, 8), &path("adx.wav"))
        .unwrap();
    ran(&[
        "LOCAL -err_detect explode -i TMP.adx -map 0:a:0 -af atrim=end_sample=8 \
         -c:a pcm_s16le adx.wav",
    ]);
    media.check_file(&path("image.bmp")).unwrap();
    ran(&["-xerror LOCAL -threads 2 -i image.bmp -map 0 -f null -"]);
    media.check_file(&source).unwrap();
    ran(&[]);
    // Nothing is left beside the results.
    assert_eq!(fs::read_dir(scratch).unwrap().count(), 0);
    let hidden = fs::read_dir(root)
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with(".tmp")
        })
        .count();
    assert_eq!(hidden, 0);
}

#[cfg(unix)]
#[test]
fn conversions_that_change_the_media_fail() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let cfg = recorder(root);
    let media = cfg.media();
    let source = root.join("source.wav");
    let refused = |result: Result<PathBuf, FfmpegError>, ran: usize, text: &str| {
        let error = Error::from(result.unwrap_err());
        assert_eq!(error.to_string(), format!("export failed: {text}"));
        assert_eq!(commands(root).len(), ran, "{text}");
    };
    fs::write(&source, wav(2, 48_000, &[7; 32])).unwrap();
    fs::write(root.join("sound"), wav(2, 48_000, &[8; 32])).unwrap();
    refused(
        media.encode_flac(&source, root),
        2,
        "FLAC PCM roundtrip mismatch",
    );
    // MP3 changes the samples and pads them by up to one of its frames, but nothing else.
    media.encode_mp3(&source, root).unwrap();
    commands(root);
    let changed = "MP3 channel/rate/duration verification failed";
    for decoded in [
        wav(1, 48_000, &[7; 32]),
        wav(2, 44_100, &[7; 32]),
        wav(2, 48_000, &[7; (8 + 1153) * 4]),
    ] {
        fs::write(root.join("sound"), decoded).unwrap();
        refused(media.encode_mp3(&source, root), 2, changed);
    }
    fs::write(root.join("sound"), wav(2, 48_000, &[7; 32])).unwrap();
    for shape in [(1, 48_000, 8), (2, 44_100, 8), (2, 48_000, 7)] {
        let target = root.join("adx.wav");
        refused(
            media
                .decode_adx(b"adx", shape, &target)
                .map(|()| target.clone()),
            1,
            "ADX decoded PCM length or format mismatch",
        );
    }
    refused(
        media.encode_mp4(&root.join("movie.mkv"), None),
        2,
        "video frame count mismatch: declared None, decoded Some(8)",
    );
    // These are known before FFmpeg starts.
    for (channels, rate, text) in [
        (3, 48_000, "MP3 requires nonempty mono/stereo PCM"),
        (
            1,
            12_345,
            "MP3 sample rate is unsupported without resampling",
        ),
    ] {
        fs::write(&source, wav(channels, rate, &[7; 12])).unwrap();
        refused(media.encode_mp3(&source, root), 0, text);
    }
    fs::write(&source, b"RIFF").unwrap();
    refused(media.encode_mp3(&source, root), 0, "invalid PCM WAV output");
}
