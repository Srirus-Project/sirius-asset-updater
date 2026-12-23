//! Counting admission gate, used for FFmpeg processes, CPU work and decoder stages.
use crate::Error;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Condvar, Mutex,
};
use std::time::{Duration, Instant};
#[derive(Default)]
pub(crate) struct Gate {
    active: Mutex<usize>,
    changed: Condvar,
    #[cfg(test)]
    observer: std::sync::OnceLock<Observer>,
}
#[cfg(test)]
type Observer = Box<dyn Fn(bool) + Send + Sync>;
pub(crate) struct Permit<'a>(&'a Gate);

/// Why a gate gave no permit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The gate admits nobody.
    ZeroLimit,
    Cancelled,
    TimedOut,
    /// Another holder panicked while it changed the count.
    Poisoned,
}
impl Refused {
    /// Only the waiter knows what it waited for, so it gives the text for a timeout.
    pub(crate) fn describe(self, timed_out: &str) -> Error {
        match self {
            Self::ZeroLimit => Error::Config,
            Self::Cancelled => Error::Cancelled,
            Self::TimedOut => Error::Export(timed_out.into()),
            Self::Poisoned => Error::Verification,
        }
    }
}

impl Gate {
    pub(crate) fn acquire(
        &self,
        limit: usize,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Permit<'_>, Refused> {
        if limit == 0 {
            return Err(Refused::ZeroLimit);
        }
        let mut active = self.active.lock().map_err(|_| Refused::Poisoned)?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Refused::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Refused::TimedOut);
            }
            if *active < limit {
                *active += 1;
                #[cfg(test)]
                self.observed(true);
                return Ok(Permit(self));
            }
            active = self
                .changed
                .wait_timeout(active, Duration::from_millis(20).min(deadline - now))
                .map_err(|_| Refused::Poisoned)?
                .0;
        }
    }
    /// Reports every permit from now on: `true` when it is given, `false` when it comes back. Tests see
    /// the order in which work takes and returns its permits. The observer must not use this gate.
    #[cfg(test)]
    pub(crate) fn observe(&self, observer: impl Fn(bool) + Send + Sync + 'static) {
        assert!(self.observer.set(Box::new(observer)).is_ok());
    }
    #[cfg(test)]
    fn observed(&self, given: bool) {
        if let Some(observer) = self.observer.get() {
            observer(given);
        }
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut active = self
            .0
            .active
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *active = active.saturating_sub(1);
        #[cfg(test)]
        self.0.observed(false);
        self.0.changed.notify_one();
    }
}
