//! Approximate process-tree CPU feedback. This gates new work; it is not an OS quota.
use crate::{
    pause::{check, pause},
    sampler::sample,
};
use serde::Deserialize;
use sirius_asset_core::Error;
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub sample_ms: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            sample_ms: 250,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), Error> {
        if !(50..=60_000).contains(&self.sample_ms) || (self.enabled && !cfg!(unix)) {
            return Err(Error::Config);
        }
        Ok(())
    }
}
fn wait_with(
    config: &Config,
    budget: usize,
    cancel: &AtomicBool,
    deadline: Instant,
    mut sample: impl FnMut() -> Result<f64, Error>,
) -> Result<(), Error> {
    if !config.enabled {
        return Ok(());
    }
    loop {
        check(cancel, deadline)?;
        let usage = sample()?;
        check(cancel, deadline)?;
        if !usage.is_finite() || usage < 0.0 {
            return Err(Error::Verification);
        }
        if usage < budget.max(1) as f64 * 100.0 {
            return Ok(());
        }
        pause(cancel, deadline, Duration::from_millis(config.sample_ms))?;
    }
}
/// Returns once the usage is below `budget` full cores.
pub(crate) fn wait(
    config: &Config,
    budget: usize,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(), Error> {
    wait_with(config, budget, cancel, deadline, || {
        sample(config.sample_ms, cancel, deadline)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    #[test]
    fn high_usage_waits_then_recovers_and_deadline_cancel_and_failure_remain_bounded() {
        let cfg = Config {
            enabled: true,
            sample_ms: 50,
        };
        let cancel = AtomicBool::new(false);
        let mut values = [250.0, 120.0, 30.0].into_iter();
        wait_with(
            &cfg,
            1,
            &cancel,
            Instant::now() + Duration::from_secs(1),
            || Ok(values.next().unwrap()),
        )
        .unwrap();
        assert!(values.next().is_none());
        assert!(wait_with(
            &cfg,
            1,
            &cancel,
            Instant::now() + Duration::from_millis(60),
            || Ok(200.0)
        )
        .is_err());
        assert!(matches!(
            wait_with(
                &cfg,
                1,
                &cancel,
                Instant::now() + Duration::from_secs(1),
                || Err(Error::Io)
            ),
            Err(Error::Io)
        ));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                cancel.store(true, Ordering::Relaxed);
            });
            assert!(matches!(
                wait_with(
                    &cfg,
                    1,
                    &cancel,
                    Instant::now() + Duration::from_secs(1),
                    || Ok(200.0)
                ),
                Err(Error::Cancelled)
            ));
        });
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            wait_with(
                &cfg,
                1,
                &cancel,
                Instant::now() + Duration::from_secs(1),
                || panic!("must not sample")
            ),
            Err(Error::Cancelled)
        ));
        for ms in [0, 49, 60001] {
            assert!(Config {
                enabled: false,
                sample_ms: ms
            }
            .validate()
            .is_err());
        }
    }
    #[test]
    fn a_long_sampling_interval_delays_neither_the_deadline_nor_cancellation() {
        let config = Config {
            enabled: true,
            sample_ms: 60_000,
        };
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let result = wait_with(
            &config,
            1,
            &cancel,
            started + Duration::from_millis(50),
            || Ok(200.0),
        );
        assert!(
            matches!(result, Err(Error::Export(message)) if message == "CPU throttle timed out")
        );
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(60);
                wait_with(&config, 1, &cancel, deadline, || Ok(200.0))
            });
            std::thread::sleep(Duration::from_millis(50));
            assert!(!waiter.is_finished());
            cancel.store(true, Ordering::Relaxed);
            assert!(matches!(waiter.join().unwrap(), Err(Error::Cancelled)));
        });
        assert!(started.elapsed() < Duration::from_secs(10));
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "bounded child fixture used only by the Linux load-response test"]
    fn load_child_fixture() {
        if std::env::var("SIRIUS_CPU_LOAD_CHILD").as_deref() != Ok("1") {
            return;
        }
        // Hard bound survives a failed parent, with no shell or external stress utility.
        let until = Instant::now() + Duration::from_secs(15);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(move || {
                    let mut value = 1u64;
                    while Instant::now() < until {
                        for _ in 0..10000 {
                            value = std::hint::black_box(
                                value.wrapping_mul(6364136223846793005).wrapping_add(1),
                            );
                        }
                    }
                    std::hint::black_box(value);
                });
            }
        });
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an isolated Linux runtime with at least two available CPU cores"]
    fn linux_real_child_load_blocks_cancels_and_recovers() {
        use sirius_asset_testkit::child;
        let cancel = AtomicBool::new(false);
        let cfg = Config {
            enabled: true,
            sample_ms: 250,
        };
        let child = child::start(
            child::command(module_path!(), "load_child_fixture").env("SIRIUS_CPU_LOAD_CHILD", "1"),
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut high = 0;
        let mut maximum = 0f64;
        while high < 3 {
            assert!(
                Instant::now() < deadline,
                "could not sustain more than one core of child CPU load"
            );
            let usage = sample(cfg.sample_ms, &cancel, deadline).unwrap();
            maximum = maximum.max(usage);
            high = if usage > 120.0 { high + 1 } else { 0 };
            if high < 3 {
                std::thread::sleep(Duration::from_millis(270));
            }
        }
        let started = Instant::now();
        assert!(
            matches!(wait(&cfg, 1, &cancel, Instant::now() + Duration::from_millis(700)), Err(Error::Export(message)) if message == "CPU throttle timed out")
        );
        assert!(started.elapsed() >= Duration::from_millis(650));
        assert!(started.elapsed() < Duration::from_secs(2));
        let blocked_ms = started.elapsed().as_millis();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                cancel.store(true, Ordering::Relaxed);
            });
            assert!(matches!(
                wait(&cfg, 1, &cancel, Instant::now() + Duration::from_secs(2)),
                Err(Error::Cancelled)
            ));
        });
        drop(child); // Reap before checking that admission resumes after load disappears.
        cancel.store(false, Ordering::Relaxed);
        let recovery = Instant::now();
        wait(&cfg, 1, &cancel, Instant::now() + Duration::from_secs(3)).unwrap();
        eprintln!(
            "real_child_load maximum_percent={maximum:.1} blocked_ms={} recovery_ms={}",
            blocked_ms,
            recovery.elapsed().as_millis()
        );
    }
}
