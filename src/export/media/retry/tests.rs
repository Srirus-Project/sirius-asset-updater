use super::*;
use crate::export::tests::config;
use std::path::PathBuf;

/// Fake FFmpeg: counts invocations, fails the first `fails` with `failure` on stderr after
/// writing a partial output, refuses to overwrite an existing output, then succeeds.
fn flaky_media_tool(directory: &Path, fails: usize, failure: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let script = directory.join(format!("flaky-media-{fails}"));
    let count = directory.join(format!("flaky-count-{fails}"));
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nn=$(cat '{count}' 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > '{count}'\nfor target do :; done\nif [ -e \"$target\" ]; then echo 'output already exists' >&2; exit 1; fi\nif [ $n -le {fails} ]; then printf partial > \"$target\"; {failure}; fi\nprintf complete > \"$target\"\n",
            count = count.display(),
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    (script, count)
}

fn invocations(count: &Path) -> usize {
    fs::read_to_string(count)
        .map(|s| s.trim().parse().unwrap())
        .unwrap_or(0)
}

#[test]
fn media_retry_recovers_transient_failures_with_fresh_output() {
    use std::sync::atomic::Ordering;
    let transient = "echo 'Resource temporarily unavailable' >&2; exit 1";
    for (attempts, succeeds) in [(1, false), (2, false), (3, true), (5, true)] {
        let directory = tempfile::tempdir().unwrap();
        let (script, count) = flaky_media_tool(directory.path(), 2, transient);
        let mut cfg = config(directory.path());
        cfg.ffmpeg = script;
        cfg.media_retry.attempts = attempts;
        cfg.media_retry.delay_ms = 0;
        cfg.media_retry.max_delay_ms = 0;
        let output = directory.path().join("out.flac");
        // Exercise the CLI encoding path, which holds its stage slot across attempts.
        let result = cfg.encode_media(
            crate::media_backend::Encoding::Flac,
            &directory.path().join("in.wav"),
            &output,
            &[output.as_os_str().to_owned()],
        );
        assert_eq!(result.is_ok(), succeeds, "attempts {attempts}");
        assert_eq!(invocations(&count), attempts.min(3));
        assert_eq!(
            cfg.media_retries.load(Ordering::Relaxed),
            attempts.min(3) - 1
        );
        if succeeds {
            // A partial output from a failed attempt is never reused.
            assert_eq!(fs::read(&output).unwrap(), b"complete");
        } else {
            assert!(
                matches!(result, Err(Error::Export(m)) if m.contains("temporarily unavailable"))
            );
        }
    }
    // A child killed by a signal is transient too; a deterministic failure is not retried.
    let directory = tempfile::tempdir().unwrap();
    let (script, count) = flaky_media_tool(directory.path(), 1, "kill -9 $$");
    let mut cfg = config(directory.path());
    cfg.ffmpeg = script;
    cfg.media_retry.attempts = 2;
    cfg.media_retry.delay_ms = 1;
    let output = directory.path().join("signal.wav");
    cfg.ffmpeg_to(&[output.as_os_str().to_owned()], &[&output])
        .unwrap();
    assert_eq!(invocations(&count), 2);
    for failure in [
        "echo 'Invalid data found when processing input' >&2; exit 1",
        "exit 1",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let (script, count) = flaky_media_tool(directory.path(), 1, failure);
        let mut cfg = config(directory.path());
        cfg.ffmpeg = script;
        cfg.media_retry.attempts = 8;
        cfg.media_retry.delay_ms = 0;
        cfg.media_retry.max_delay_ms = 0;
        let output = directory.path().join("x.mp3");
        assert!(cfg
            .ffmpeg_to(&[output.as_os_str().to_owned()], &[&output])
            .is_err());
        assert_eq!(invocations(&count), 1);
        assert_eq!(cfg.media_retries.load(Ordering::Relaxed), 0);
    }
    // A missing executable is a permanent spawn failure.
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config(directory.path());
    cfg.ffmpeg = directory.path().join("missing-executable");
    cfg.media_retry.attempts = 8;
    cfg.media_retry.delay_ms = 0;
    cfg.media_retry.max_delay_ms = 0;
    assert!(cfg.ffmpeg(&[]).is_err());
    assert_eq!(cfg.media_retries.load(Ordering::Relaxed), 0);
}

#[test]
fn media_retry_backoff_releases_permits_and_stops_on_cancel_or_deadline() {
    use std::sync::{atomic::Ordering, Arc};
    let transient = "echo 'Connection reset by peer' >&2; exit 1";
    let directory = tempfile::tempdir().unwrap();
    let (script, count) = flaky_media_tool(directory.path(), 8, transient);
    let mut cfg = config(directory.path());
    cfg.ffmpeg = script.clone();
    cfg.media_concurrency = 1;
    cfg.media_retry.attempts = 3;
    cfg.media_retry.delay_ms = 10_000;
    cfg.media_retry.max_delay_ms = 10_000;
    let cfg = Arc::new(cfg);
    let worker_cfg = cfg.clone();
    let output = directory.path().join("backoff.mp4");
    let worker_output = output.clone();
    let worker = std::thread::spawn(move || {
        worker_cfg.ffmpeg_to(&[worker_output.as_os_str().to_owned()], &[&worker_output])
    });
    let started = std::time::Instant::now();
    while cfg.media_retries.load(Ordering::Relaxed) == 0 {
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // During backoff the media slot is free for other work and the partial output is gone.
    let other = std::sync::atomic::AtomicBool::new(false);
    let permit = cfg
        .media_gate
        .acquire(
            1,
            &other,
            std::time::Instant::now() + std::time::Duration::from_millis(500),
        )
        .unwrap();
    drop(permit);
    assert!(!output.exists());
    let cancelled = std::time::Instant::now();
    cfg.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
    assert!(cancelled.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(invocations(&count), 1);

    // Cancellation while a child runs kills it and is never retried.
    let directory = tempfile::tempdir().unwrap();
    let (script, count) = flaky_media_tool(
        directory.path(),
        8,
        "sleep 3; echo 'Resource temporarily unavailable' >&2; exit 1",
    );
    let mut cfg = config(directory.path());
    cfg.ffmpeg = script;
    cfg.media_retry.attempts = 8;
    cfg.media_retry.delay_ms = 0;
    cfg.media_retry.max_delay_ms = 0;
    let cfg = Arc::new(cfg);
    let worker_cfg = cfg.clone();
    let output = directory.path().join("running.mp4");
    let worker = std::thread::spawn(move || {
        worker_cfg.ffmpeg_to(&[output.as_os_str().to_owned()], &[&output])
    });
    let started = std::time::Instant::now();
    while invocations(&count) == 0 {
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    cfg.cancel.store(true, Ordering::Relaxed);
    assert!(worker.join().unwrap().is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(invocations(&count), 1);
    assert_eq!(cfg.media_retries.load(Ordering::Relaxed), 0);

    // A retry whose backoff would pass media_timeout_seconds is not attempted or waited for.
    let directory = tempfile::tempdir().unwrap();
    let (script, count) = flaky_media_tool(directory.path(), 8, transient);
    let mut cfg = config(directory.path());
    cfg.ffmpeg = script;
    cfg.media_timeout_seconds = 1;
    cfg.media_retry.attempts = 8;
    cfg.media_retry.delay_ms = 5_000;
    cfg.media_retry.max_delay_ms = 5_000;
    let output = directory.path().join("deadline.mp4");
    let started = std::time::Instant::now();
    assert!(cfg
        .ffmpeg_to(&[output.as_os_str().to_owned()], &[&output])
        .is_err());
    assert!(started.elapsed() < std::time::Duration::from_millis(900));
    assert_eq!(invocations(&count), 1);
    assert_eq!(cfg.media_retries.load(Ordering::Relaxed), 0);
}
