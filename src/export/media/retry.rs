//! FFmpeg commands with retries: one deadline for all attempts and the waits between them.
use super::{process::AttemptError, FfmpegError, Media};
use sirius_asset_core::log;
use std::{fs, path::Path};

/// How often a command may run when it fails for a reason that can pass.
#[derive(Clone, Copy)]
pub(in crate::export) struct Retry {
    pub(in crate::export) attempts: usize,
    pub(in crate::export) delay_ms: u64,
    pub(in crate::export) max_delay_ms: u64,
}
impl Retry {
    /// Delay before retry number `retry` (0-based): doubling, capped, without jitter.
    pub(in crate::export) fn delay(&self, retry: usize) -> std::time::Duration {
        std::time::Duration::from_millis(
            self.delay_ms
                .saturating_mul(1u64.checked_shl(retry as u32).unwrap_or(u64::MAX))
                .min(self.max_delay_ms),
        )
    }
}
impl Media<'_> {
    /// Runs one command that creates no files, or overwrites the ones it creates.
    pub(in crate::export) fn run(&self, args: &[std::ffi::OsString]) -> Result<(), FfmpegError> {
        self.run_to(args, &[])
    }
    /// `outputs` are files the command creates without `-y`; they are removed before a retry so
    /// every attempt starts from a fresh output rather than a partial one.
    pub(in crate::export) fn run_to(
        &self,
        args: &[std::ffi::OsString],
        outputs: &[&Path],
    ) -> Result<(), FfmpegError> {
        self.run_until(args, std::time::Instant::now() + self.timeout, outputs)
    }
    /// All attempts, admission waits and backoff share `deadline`; a retry that could not start
    /// before it is not attempted.
    pub(in crate::export) fn run_until(
        &self,
        args: &[std::ffi::OsString],
        deadline: std::time::Instant,
        outputs: &[&Path],
    ) -> Result<(), FfmpegError> {
        let mut retry = 0;
        loop {
            let error = match self.attempt(args, deadline) {
                Ok(()) => return Ok(()),
                Err(AttemptError::Final(error)) => return Err(error),
                Err(AttemptError::Transient(error)) => error,
            };
            if retry + 1 >= self.retry.attempts || self.admission.is_cancelled() {
                return Err(error);
            }
            let delay = self.retry.delay(retry);
            let resume = match std::time::Instant::now().checked_add(delay) {
                Some(resume) if resume < deadline => resume,
                _ => return Err(error),
            };
            for output in outputs {
                match fs::remove_file(output) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            retry += 1;
            self.counters
                .retries
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // Paths and stderr are deliberately not logged here.
            tracing::warn!(
                target: log::EXPORT,
                stage = "media_retry",
                attempt = retry,
                max_attempts = self.retry.attempts,
                delay_ms = delay.as_millis() as u64,
                "Media process failed transiently; retrying"
            );
            // Backoff holds no media or CPU permit and observes cancellation every 20 ms.
            loop {
                self.admission.check_cancelled()?;
                let now = std::time::Instant::now();
                if now >= resume {
                    break;
                }
                std::thread::sleep((resume - now).min(std::time::Duration::from_millis(20)));
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
