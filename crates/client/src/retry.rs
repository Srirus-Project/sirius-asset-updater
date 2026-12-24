//! Repeated requests: how often, how long apart and after which errors.
use serde::Deserialize;
use sirius_asset_core::Error;
use std::{future::Future, time::Duration};

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Retry {
    pub attempts: usize,
    pub delay_ms: u64,
    pub max_delay_ms: u64,
}
impl Default for Retry {
    fn default() -> Self {
        Self {
            attempts: 3,
            delay_ms: 250,
            max_delay_ms: 5000,
        }
    }
}
impl Retry {
    pub(crate) fn validate(&self) -> bool {
        (1..=8).contains(&self.attempts)
            && (1..=10_000).contains(&self.delay_ms)
            && (1..=30_000).contains(&self.max_delay_ms)
            && self.delay_ms <= self.max_delay_ms
    }
    /// Sends requests until one succeeds, one fails for good or no attempt is left. `failed` is told of every
    /// failed attempt, because each kind of request has a log event of its own.
    pub(crate) async fn run<T, F: Future<Output = Result<T, Error>>>(
        &self,
        mut request: impl FnMut() -> F,
        failed: impl Fn(Failed<'_>),
    ) -> Result<T, Error> {
        let mut attempt = 0;
        loop {
            let error = match request().await {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            let last = !self.retry(&error, attempt);
            failed(Failed {
                attempt: attempt + 1,
                error: &error,
                last,
            });
            if last {
                return Err(error);
            }
            tokio::time::sleep(self.delay(attempt)).await;
            attempt += 1;
        }
    }
    pub(crate) fn retry(&self, error: &Error, attempt: usize) -> bool {
        attempt.saturating_add(1) < self.attempts
            && matches!(error, Error::Transport | Error::Status(429 | 500..=599))
    }
    pub(crate) fn delay(&self, attempt: usize) -> Duration {
        Duration::from_millis(
            self.delay_ms
                .saturating_mul(1u64.checked_shl(attempt as u32).unwrap_or(u64::MAX))
                .min(self.max_delay_ms),
        )
    }
}

/// An attempt that failed.
pub(crate) struct Failed<'a> {
    /// Counts from 1.
    pub(crate) attempt: usize,
    pub(crate) error: &'a Error,
    /// No other attempt follows.
    pub(crate) last: bool,
}
