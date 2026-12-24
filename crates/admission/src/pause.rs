//! Interruptible sleep of the CPU throttle and its sampler.
use sirius_asset_core::{cancel, Error};
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

/// Fails once the wait is cancelled or its deadline has passed.
pub(crate) fn check(cancel: &AtomicBool, deadline: Instant) -> Result<(), Error> {
    cancel::check(cancel)?;
    if Instant::now() >= deadline {
        return Err(Error::Export("CPU throttle timed out".into()));
    }
    Ok(())
}

/// Sleeps for `duration` unless the wait ends first.
pub(crate) fn pause(
    cancel: &AtomicBool,
    deadline: Instant,
    duration: Duration,
) -> Result<(), Error> {
    let until = (Instant::now() + duration).min(deadline);
    while Instant::now() < until {
        check(cancel, deadline)?;
        std::thread::sleep(
            Duration::from_millis(20).min(until.saturating_duration_since(Instant::now())),
        );
    }
    check(cancel, deadline)
}
