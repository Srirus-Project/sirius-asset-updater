//! What a `Media` borrows, owned by a test, and the permits, errors and log lines of its commands.
use crate::{Counters, Media, Retry, Strategy};
use sirius_asset_admission::testing::Limits;
use std::{path::PathBuf, time::Duration};
#[cfg(unix)]
use {
    crate::{backend::Encoding, FfmpegError},
    sirius_asset_admission::{
        stages::Stage,
        testing::{Trace, ATTEMPT},
    },
    sirius_asset_core::Error,
    sirius_asset_testkit::log::Capture,
    std::{sync::atomic::Ordering, time::Instant},
};

pub(crate) struct Setup {
    pub(crate) ffmpeg: PathBuf,
    pub(crate) timeout: Duration,
    pub(crate) retry: Retry,
    pub(crate) strategy: Strategy,
    pub(crate) counters: Counters,
    pub(crate) limits: Limits,
}
impl Setup {
    pub(crate) fn new(ffmpeg: impl Into<PathBuf>) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
            timeout: Duration::from_secs(120),
            retry: Retry {
                attempts: 1,
                delay_ms: 1000,
                max_delay_ms: 4000,
            },
            strategy: Strategy::Cli,
            counters: Counters::default(),
            limits: Limits::default(),
        }
    }
    /// The program that the ignored tests need.
    pub(crate) fn real() -> Self {
        Self::new(std::env::var("SIRIUS_TEST_FFMPEG").unwrap())
    }
    pub(crate) fn media(&self) -> Media<'_> {
        Media {
            ffmpeg: &self.ffmpeg,
            key_env: "UNUSED_TEST_KEY",
            timeout: self.timeout,
            retry: self.retry,
            strategy: self.strategy,
            admission: self.limits.admission(),
            counters: &self.counters,
        }
    }
}

/// A WAV file of 16-bit samples.
pub(crate) fn wav(channels: u16, rate: u32, pcm: &[u8]) -> Vec<u8> {
    let frame = channels * 2;
    [
        &b"RIFF"[..],
        &(36 + pcm.len() as u32).to_le_bytes(),
        b"WAVEfmt \x10\0\0\0\x01\0",
        &channels.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * u32::from(frame)).to_le_bytes(),
        &frame.to_le_bytes(),
        b"\x10\0data",
        &(pcm.len() as u32).to_le_bytes(),
        pcm,
    ]
    .concat()
}

/// An FFmpeg that runs `script`. Its last argument is `$target`.
#[cfg(unix)]
pub(crate) fn program(directory: &std::path::Path, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = directory.join("ffmpeg");
    std::fs::write(
        &path,
        format!("#!/bin/sh\nfor target do :; done\n{script}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[test]
fn delay_before_a_retry_doubles_up_to_its_limit() {
    let retry = Retry {
        attempts: 8,
        delay_ms: 1000,
        max_delay_ms: 4000,
    };
    let delays: Vec<_> = (0..4).map(|n| retry.delay(n).as_millis()).collect();
    assert_eq!(delays, [1000, 2000, 4000, 4000]);
    assert_eq!(retry.delay(200).as_millis(), 4000);
}

/// Every attempt takes a media slot of the export, one of the service, then CPU of both. The encoding
/// stage is around all attempts.
#[cfg(unix)]
#[test]
fn ffmpeg_attempts_take_media_before_cpu_and_hold_nothing_between_attempts() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    // Every second start fails for a reason that can pass.
    let mut cfg = Setup::new(program(
        root,
        &format!(
            "if [ -e '{0}' ]; then rm '{0}'; printf done > \"$target\"; exit; fi\n\
             touch '{0}'; echo 'Resource temporarily unavailable' >&2; exit 1",
            root.join("failed").display()
        ),
    ));
    cfg.limits = Limits::single();
    cfg.retry = Retry {
        attempts: 2,
        delay_ms: 1,
        max_delay_ms: 1,
    };
    let trace = Trace::of(cfg.limits.admission());
    let output = root.join("out");
    let command = [output.clone().into_os_string()];
    cfg.media().run_to(&command, &[&output]).unwrap();
    assert_eq!(trace.take(), format!("{ATTEMPT} {ATTEMPT}"));

    for (encoding, stage) in [
        (Encoding::Flac, "audio"),
        (Encoding::Mp3, "audio"),
        (Encoding::Mp4, "video"),
    ] {
        for strategy in [Strategy::Cli, Strategy::Auto] {
            std::fs::remove_file(&output).unwrap();
            cfg.strategy = strategy;
            let missing = root.join("missing");
            cfg.media()
                .encode(encoding, &missing, &output, &command)
                .unwrap();
            // The libraries get their own permits, but the stage is not given back before the fallback.
            let attempts = if strategy == Strategy::Auto && cfg!(feature = "media-ffi") {
                3
            } else {
                2
            };
            assert_eq!(
                trace.take(),
                format!(
                    "+{stage} {}-{stage}",
                    format!("{ATTEMPT} ").repeat(attempts)
                )
            );
        }
    }
    assert_eq!(cfg.counters.fallbacks.load(Ordering::Relaxed), 3);
}

/// Operators follow both lines under the target of the export, wherever the code lives.
#[cfg(unix)]
#[test]
fn retries_and_fallbacks_are_logged_for_the_export() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let mut cfg = Setup::new(program(directory.path(), "echo 'timed out' >&2; exit 1"));
    cfg.strategy = Strategy::Auto;
    cfg.retry = Retry {
        attempts: 3,
        delay_ms: 1,
        max_delay_ms: 60_000,
    };
    let capture = Capture::start();
    let media = cfg.media();
    media
        .encode(Encoding::Flac, &missing, &directory.path().join("out"), &[])
        .unwrap_err();
    let events: Vec<_> = capture
        .events()
        .into_iter()
        .map(|event| {
            assert_eq!(event.level, tracing::Level::WARN);
            assert_eq!(event.target, "sirius_asset_updater::export");
            let fields = event
                .fields
                .iter()
                .map(|(name, value)| format!(" {name}={value}"));
            event.message.clone() + &fields.collect::<String>()
        })
        .collect();
    let retry = |attempt: u32, delay: u32| {
        format!(
            "Media process failed transiently; retrying attempt={attempt} delay_ms={delay} \
             max_attempts=3 stage=media_retry"
        )
    };
    assert_eq!(
        events,
        [
            "Media encoding fell back to CLI stage=media_cli_fallback".into(),
            retry(1, 1),
            retry(2, 2),
        ]
    );
}

/// Waiting for the stage and the command itself share one timeout, also when the command is the
/// fallback of the libraries.
#[cfg(unix)]
#[test]
fn encoding_has_one_deadline_for_its_stage_and_its_command() {
    std::thread::scope(|scope| {
        for strategy in [Strategy::Cli, Strategy::Auto] {
            scope.spawn(move || check_encoding_deadline(strategy));
        }
    });
}

#[cfg(unix)]
fn check_encoding_deadline(strategy: Strategy) {
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = Setup::new(program(directory.path(), "exec sleep 60"));
    cfg.strategy = strategy;
    cfg.limits = Limits::single();
    cfg.timeout = Duration::from_secs(4);
    let admission = cfg.limits.admission();
    let held = admission.stage(Stage::VideoEncode).unwrap();
    let output = directory.path().join("out");
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        let encoding = scope.spawn(|| {
            cfg.media().encode(
                Encoding::Mp4,
                &output,
                &output,
                &[output.clone().into_os_string()],
            )
        });
        std::thread::sleep(Duration::from_secs(3));
        drop(held);
        encoding.join().unwrap()
    });
    assert!(matches!(result, Err(FfmpegError::Stopped)), "{result:?}");
    assert!((4..7).contains(&started.elapsed().as_secs()));
    let fallbacks = cfg.counters.fallbacks.load(Ordering::Relaxed);
    assert_eq!(fallbacks, usize::from(strategy == Strategy::Auto));
}

#[cfg(unix)]
#[test]
fn only_ffmpeg_that_ran_can_say_that_the_data_is_bad() {
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = Setup::new(program(directory.path(), "echo 'Invalid data' >&2; exit 1"));
    let failed = cfg.media().run(&[]).unwrap_err();
    assert!(failed.is_bad_data());
    assert_eq!(
        Error::from(failed).to_string(),
        "export failed: media decode: exit status: 1: Invalid data\n"
    );
    // It writes no progress, so there is no number of frames either.
    cfg.ffmpeg = program(directory.path(), "exit 0");
    let frames = cfg
        .media()
        .check_video_frames(&directory.path().join("movie"), Some(8))
        .unwrap_err();
    assert!(frames.is_bad_data());
    assert_eq!(
        Error::from(frames).to_string(),
        "export failed: video frame count mismatch: declared Some(8), decoded None"
    );
    cfg.limits.cancel.store(true, Ordering::Relaxed);
    let cancelled = cfg.media().run(&[]).unwrap_err();
    assert!(!cancelled.is_bad_data());
    assert!(matches!(Error::from(cancelled), Error::Cancelled));
    cfg.limits.cancel.store(false, Ordering::Relaxed);
    cfg.ffmpeg = directory.path().join("missing");
    assert!(!cfg.media().run(&[]).unwrap_err().is_bad_data());
    for (error, text) in [
        (FfmpegError::Stopped, "media decoder cancelled or timed out"),
        (FfmpegError::LibraryTimeout, "media conversion timed out"),
        (FfmpegError::Library, "FFI media conversion failed"),
        (FfmpegError::Wav, "invalid PCM WAV output"),
    ] {
        assert!(!error.is_bad_data());
        assert_eq!(
            Error::from(error).to_string(),
            format!("export failed: {text}")
        );
    }
}
