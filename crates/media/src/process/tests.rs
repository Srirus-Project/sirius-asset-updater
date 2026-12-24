use super::*;
use crate::tests::Setup;
use sirius_asset_admission::gate::Gate;
use sirius_asset_core::Error;
use std::fs;

#[test]
fn service_media_gate_bounds_independent_exports_and_releases_cancelled_waiters() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{atomic::Ordering, Arc};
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

#[test]
fn media_process_gate_bounds_children_and_cancels_or_times_out_before_spawn() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::Ordering;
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

#[test]
fn cancelled_or_timed_out_media_process_is_killed_and_reaped() {
    use std::{
        os::unix::fs::PermissionsExt,
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };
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
