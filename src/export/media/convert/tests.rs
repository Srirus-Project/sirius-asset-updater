use super::*;
use crate::export::tests::config;
#[cfg(feature = "media-ffi")]
use std::process::Command;

#[test]
fn media_backend_config_is_explicit_and_cancel_does_not_fallback() {
    use crate::media_backend::{Backend, Encoding};
    assert!(yaml_serde::from_str::<Backend>("unknown").is_err());
    assert_eq!(Backend::default(), Backend::Cli);
    assert!(Backend::Auto.validate().is_ok());
    assert_eq!(Backend::Ffi.validate().is_ok(), cfg!(feature = "media-ffi"));
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config(directory.path());
    cfg.media_backend = Backend::Auto;
    cfg.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        cfg.encode_media(
            Encoding::Flac,
            &directory.path().join("in.wav"),
            &directory.path().join("out.flac"),
            &[]
        ),
        Err(Error::Cancelled)
    ));
    assert_eq!(
        cfg.media_fallbacks
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
}

#[cfg(feature = "media-ffi")]
#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG and ffprobe for real timing fallback verification"]
fn auto_video_timing_fallback_cleans_partial_output_and_matches_cli() {
    use crate::media_backend::{Backend, Encoding};
    use std::sync::atomic::Ordering;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config(directory.path());
    cfg.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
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
        cfg.ffmpeg(&[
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
            cfg.ffmpeg(&[
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "testsrc2=size=16x16:rate=25:duration=0.48".into(),
                "-c:v".into(),
                "mpeg2video".into(),
                elementary.as_os_str().to_owned(),
            ])
            .unwrap();
            cfg.ffmpeg(&[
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
        cfg.media_backend = Backend::Ffi;
        assert!(cfg
            .encode_media(Encoding::Mp4, &source, &output, &args(&output))
            .is_err());
        assert!(!output.exists(), "failed FFI must remove partial output");
        assert_eq!(cfg.media_fallbacks.load(Ordering::Relaxed), 0);
        cfg.media_backend = Backend::Auto;
        cfg.encode_media(Encoding::Mp4, &source, &output, &args(&output))
            .unwrap();
        assert_eq!(cfg.media_fallbacks.swap(0, Ordering::Relaxed), 1);
        assert_eq!(cfg.ffi_conversions.load(Ordering::Relaxed), 0);
        cfg.ffmpeg(&args(&baseline)).unwrap();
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
    use crate::{media_backend::Encoding, stage_limits::Stage};
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config(root.path());
    cfg.stage_limits.auto_tune = true;
    cfg.detected_cpus = 2;
    cfg.cpu.budget_ratio = 0.5;
    cfg.stage_limits.audio_encode = Some(64);
    cfg.stage_limits.video_encode = Some(64);
    cfg.media_timeout_seconds = 1;
    cfg.ffmpeg = root.path().join("encoder");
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
        cfg.media_timeout_seconds = 1;
        let limits = cfg.admission().effective_stage_limits().unwrap();
        let permit = cfg
            .stage_gates
            .acquire(&limits, stage, &cfg.cancel)
            .unwrap();
        let started = std::time::Instant::now();
        assert!(cfg
            .encode_media(
                encoding,
                &input,
                &output,
                &[marker.clone().into_os_string()]
            )
            .is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        assert!(!marker.exists());
        cfg.media_timeout_seconds = 5;
        let other = if matches!(stage, Stage::AudioEncode) {
            Encoding::Mp4
        } else {
            Encoding::Flac
        };
        cfg.encode_media(other, &input, &output, &[marker.clone().into_os_string()])
            .unwrap();
        fs::remove_file(&marker).unwrap();
        cfg.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(
            cfg.encode_media(
                encoding,
                &input,
                &output,
                &[marker.clone().into_os_string()]
            ),
            Err(Error::Cancelled)
        ));
        assert!(!marker.exists());
        cfg.cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        drop(permit);
        cfg.encode_media(
            encoding,
            &input,
            &output,
            &[marker.clone().into_os_string()],
        )
        .unwrap();
        fs::remove_file(&marker).unwrap();
    }
}
