use super::*;
use crate::tests::Setup;
use sirius_asset_testkit::child;
use std::{fs, sync::atomic::Ordering};
#[cfg(unix)]
use {
    crate::tests::program, sirius_asset_admission::gate::Gate, sirius_asset_core::Error,
    sirius_asset_testkit::env::Variable,
};

/// Runs on every platform, so the child is this test instead of a script.
#[test]
fn child_is_gone_when_cancellation_or_the_deadline_stops_it() {
    const READY: &str = "SIRIUS_TEST_CHILD_READY";
    if let Some(ready) = std::env::var_os(READY) {
        fs::write(ready, "").unwrap();
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    for cancelled in [true, false] {
        let ready = directory.path().join(format!("ready-{cancelled}"));
        let mut child = child::command(
            module_path!(),
            "child_is_gone_when_cancellation_or_the_deadline_stops_it",
        )
        .env(READY, &ready)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
        let started = Instant::now();
        while !ready.exists() {
            assert!(child.try_wait().unwrap().is_none(), "the child never ran");
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
        let cfg = Setup::new("unused");
        cfg.limits.cancel.store(cancelled, Ordering::Relaxed);
        let left = Duration::from_millis(if cancelled { 60_000 } else { 50 });
        let result = cfg.media().wait(&mut child, Instant::now() + left);
        assert!(matches!(result, Err(FfmpegError::Stopped)), "{result:?}");
        // Only a child that was waited for has a status at once.
        let status = child.try_wait().unwrap().expect("the child is gone");
        assert!(!status.success());
        assert!(started.elapsed() < Duration::from_secs(50));
    }
}

#[test]
fn command_reports_only_errors_and_leaves_out_the_key() {
    let cfg = Setup::new("ffmpeg");
    let command = cfg.media().command(&["-i".into(), "in".into()]);
    assert_eq!(command.get_program(), "ffmpeg");
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args, ["-v", "error", "-nostdin", "-i", "in"]);
    let removed: Vec<_> = command.get_envs().collect();
    assert_eq!(removed, [("UNUSED_TEST_KEY".as_ref(), None)]);
}

/// An FFmpeg that is being replaced or a system that is short of something can recover; a missing or
/// forbidden program cannot.
#[cfg(unix)]
#[test]
fn only_passing_reasons_not_to_start_are_worth_another_attempt() {
    for (code, transient) in [
        (libc::ETXTBSY, true),
        (libc::EINTR, true),
        (libc::EAGAIN, true),
        (libc::ENOENT, false),
        (libc::EACCES, false),
        (libc::ENOMEM, false),
    ] {
        let error = std::io::Error::from_raw_os_error(code);
        assert_eq!(transient_spawn_error(&error), transient, "{error}");
    }
}

/// Every attempt starts without the key. All else in the environment reaches FFmpeg.
#[cfg(unix)]
#[test]
fn no_attempt_sees_the_decryption_key() {
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("environment");
    let mut cfg = Setup::new(program(
        directory.path(),
        &format!(
            "echo attempt >> '{0}'; env >> '{0}'; echo 'timed out' >&2; exit 1",
            log.display()
        ),
    ));
    cfg.retry.attempts = 2;
    cfg.retry.delay_ms = 0;
    let key = Variable::new("KEY", "305419896");
    let other = Variable::new("OTHER", "kept");
    let media = Media {
        key_env: key.name(),
        ..cfg.media()
    };
    media.run(&[]).unwrap_err();
    let seen = fs::read_to_string(log).unwrap();
    let lines = |line: &str| seen.lines().filter(|seen| *seen == line).count();
    assert_eq!(lines("attempt"), 2);
    assert_eq!(lines(&format!("{}=kept", other.name())), 2);
    assert!(!seen.contains(key.name()) && !seen.contains("305419896"));
}

#[cfg(unix)]
#[test]
fn service_media_gate_bounds_independent_exports_and_releases_cancelled_waiters() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("shared-media-fixture");
    let log = directory.path().join("shared-events");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\necho start >> '{}'\nsleep 0.05\necho end >> '{}'\n",
            log.display(),
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let shared = Arc::new(Gate::default());
    let configs: Vec<_> = (0..2)
        .map(|_| {
            let mut cfg = Setup::new(script.clone());
            cfg.limits.media_concurrency = 4;
            cfg.limits.service_media_gate = Some((shared.clone(), 1));
            Arc::new(cfg)
        })
        .collect();
    assert!(!Arc::ptr_eq(
        &configs[0].limits.media_gate,
        &configs[1].limits.media_gate
    ));
    let barrier = Arc::new(std::sync::Barrier::new(9));
    let threads: Vec<_> = (0..8)
        .map(|index| {
            let cfg = configs[index % 2].clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                cfg.media().run(&[])
            })
        })
        .collect();
    barrier.wait();
    for thread in threads {
        thread.join().unwrap().unwrap();
    }
    let events = fs::read_to_string(&log).unwrap();
    assert_eq!(
        events.lines().collect::<Vec<_>>(),
        ["start", "end"].repeat(8)
    );
    fs::remove_file(&log).unwrap();
    let hold = shared
        .acquire(
            1,
            &configs[0].limits.cancel,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .unwrap();
    let cfg = configs[1].clone();
    let waiter = std::thread::spawn(move || cfg.media().run(&[]));
    std::thread::sleep(std::time::Duration::from_millis(50));
    configs[1].limits.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        waiter.join().unwrap(),
        Err(FfmpegError::Other(Error::Cancelled))
    ));
    assert!(!log.exists());
    // Deadline while waiting for the service gate also releases the local slot.
    configs[1].limits.cancel.store(false, Ordering::Relaxed);
    assert!(configs[1]
        .media()
        .run_until(
            &[],
            std::time::Instant::now() + std::time::Duration::from_millis(30),
            &[]
        )
        .is_err());
    assert!(!log.exists());
    drop(hold);
    configs[1].media().run(&[]).unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), "start\nend\n");
}

#[cfg(unix)]
#[test]
fn media_process_gate_bounds_children_and_cancels_or_times_out_before_spawn() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("media-fixture");
    let log = directory.path().join("events");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\necho start >> '{}'\nsleep 0.1\necho end >> '{}'\n",
            log.display(),
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    for limit in [1, 2] {
        let mut cfg = Setup::new(script.clone());
        cfg.limits.media_concurrency = limit;
        let cfg = std::sync::Arc::new(cfg);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(9));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let cfg = cfg.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    cfg.media().run(&[])
                })
            })
            .collect();
        barrier.wait();
        for worker in workers {
            worker.join().unwrap().unwrap();
        }
        let mut active = 0usize;
        let mut starts = 0;
        for event in fs::read_to_string(&log).unwrap().lines() {
            if event == "start" {
                active += 1;
                starts += 1;
            } else {
                active -= 1;
            }
            assert!(active <= limit);
        }
        assert_eq!(starts, 8);
        assert_eq!(active, 0);
        fs::remove_file(&log).unwrap();
    }
    let mut cfg = Setup::new(script.clone());
    cfg.limits.media_concurrency = 1;
    let cfg = std::sync::Arc::new(cfg);
    let gate = cfg.limits.media_gate.clone();
    let hold = gate
        .acquire(
            1,
            &cfg.limits.cancel,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .unwrap();
    let child_cfg = cfg.clone();
    let worker = std::thread::spawn(move || child_cfg.media().run(&[]));
    std::thread::sleep(std::time::Duration::from_millis(50));
    cfg.limits.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        worker.join().unwrap(),
        Err(FfmpegError::Other(Error::Cancelled))
    ));
    assert!(!log.exists());
    drop(hold);
    let mut cfg = std::sync::Arc::try_unwrap(cfg).ok().unwrap();
    cfg.limits.cancel.store(false, Ordering::Relaxed);
    cfg.timeout = std::time::Duration::from_secs(1);
    let hold = gate
        .acquire(
            1,
            &cfg.limits.cancel,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .unwrap();
    let started = std::time::Instant::now();
    assert!(cfg.media().run(&[]).is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(!log.exists());
    drop(hold);
    cfg.ffmpeg = directory.path().join("missing-executable");
    assert!(cfg.media().run(&[]).is_err());
    cfg.ffmpeg = script;
    cfg.media().run(&[]).unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), "start\nend\n");
}

#[cfg(unix)]
#[test]
fn cancelled_or_timed_out_media_process_is_killed_and_reaped() {
    use std::os::unix::fs::PermissionsExt;
    for cancel_requested in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("media-fixture");
        let pid_file = root.path().join("pid");
        // exec preserves the PID, so the test observes the actual long-running child.
        fs::write(
            &executable,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nexec /bin/sleep 60\n",
                pid_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let mut cfg = Setup::new(executable);
        // Parallel suites may delay shell startup past one second. Leave room
        // for its PID marker, while remaining far below the 60-second child.
        cfg.timeout = std::time::Duration::from_secs(5);
        let cancel = cfg.limits.cancel.clone();
        let started = Instant::now();
        let worker = std::thread::spawn(move || cfg.media().run(&[]));
        while !pid_file.exists() {
            if worker.is_finished() {
                panic!(
                    "media child returned before readiness marker: {:?}",
                    worker.join().unwrap()
                );
            }
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        if cancel_requested {
            cancel.store(true, Ordering::Relaxed);
        }
        assert!(worker.join().unwrap().is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
        let pid: libc::pid_t = fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Signal 0 probes existence without an external `kill` (absent in slim images);
        // a zombie would still exist, so this also proves the child was reaped.
        // SAFETY: signal 0 delivers nothing; it only checks the PID.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
}
