use super::*;
use crate::export::media::tests::Setup;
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
