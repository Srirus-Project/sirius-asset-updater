//! Retry limits of FFmpeg child processes.
use serde::{Deserialize, Serialize};
use sirius_asset_core::Error;
use sirius_asset_media::Retry;

/// Bounded retry of individual FFmpeg child processes after a failure classified as transient.
/// Scheduling only: it never changes an accepted output, so it is excluded from cache identity.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MediaRetry {
    pub attempts: usize,
    pub delay_ms: u64,
    pub max_delay_ms: u64,
}
impl Default for MediaRetry {
    fn default() -> Self {
        Self {
            attempts: 1,
            delay_ms: 1000,
            max_delay_ms: 4000,
        }
    }
}
impl MediaRetry {
    pub fn validate(&self) -> Result<(), Error> {
        if !(1..=8).contains(&self.attempts)
            || self.delay_ms > 60_000
            || self.max_delay_ms > 60_000
            || self.delay_ms > self.max_delay_ms
        {
            return Err(Error::Config);
        }
        Ok(())
    }
}
impl From<MediaRetry> for Retry {
    fn from(option: MediaRetry) -> Self {
        Self {
            attempts: option.attempts,
            delay_ms: option.delay_ms,
            max_delay_ms: option.max_delay_ms,
        }
    }
}
