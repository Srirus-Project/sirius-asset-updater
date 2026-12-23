//! FFmpeg commands under `media_retry`: one deadline for all attempts and the backoff.
use super::process::MediaFailure;
use crate::{
    export::{err, ExportConfig},
    export_options::MediaRetry,
    Error,
};
use std::{fs, path::Path};

impl MediaRetry {
    /// Delay before retry number `retry` (0-based): doubling, capped, without jitter.
    pub fn delay(&self, retry: usize) -> std::time::Duration {
        std::time::Duration::from_millis(
            self.delay_ms
                .saturating_mul(1u64.checked_shl(retry as u32).unwrap_or(u64::MAX))
                .min(self.max_delay_ms),
        )
    }
}
impl ExportConfig {
    pub(in crate::export) fn ffmpeg(&self, args: &[std::ffi::OsString]) -> Result<(), Error> {
        self.ffmpeg_to(args, &[])
    }
    /// `outputs` are files the command creates without `-y`; they are removed before a retry so
    /// every attempt starts from a fresh output rather than a partial one.
    pub(in crate::export) fn ffmpeg_to(
        &self,
        args: &[std::ffi::OsString],
        outputs: &[&Path],
    ) -> Result<(), Error> {
        self.ffmpeg_deadline(
            args,
            std::time::Instant::now() + std::time::Duration::from_secs(self.media_timeout_seconds),
            outputs,
        )
    }
    /// Runs one FFmpeg command under `media_retry`. All attempts, admission waits and backoff
    /// share `deadline`; a retry that could not start before it is not attempted.
    pub(in crate::export) fn ffmpeg_deadline(
        &self,
        args: &[std::ffi::OsString],
        deadline: std::time::Instant,
        outputs: &[&Path],
    ) -> Result<(), Error> {
        use std::sync::atomic::Ordering;
        let mut retry = 0;
        loop {
            let error = match self.ffmpeg_attempt(args, deadline) {
                Ok(()) => return Ok(()),
                Err(MediaFailure::Final(error)) => return Err(error),
                Err(MediaFailure::Transient(error)) => error,
            };
            if retry + 1 >= self.media_retry.attempts || self.cancel.load(Ordering::Relaxed) {
                return Err(error);
            }
            let delay = self.media_retry.delay(retry);
            let resume = match std::time::Instant::now().checked_add(delay) {
                Some(resume) if resume < deadline => resume,
                _ => return Err(error),
            };
            for output in outputs {
                match fs::remove_file(output) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(err(e)),
                }
            }
            retry += 1;
            self.media_retries.fetch_add(1, Ordering::Relaxed);
            // Paths and stderr are deliberately not logged here.
            tracing::warn!(
                target: "sirius_asset_updater::export",
                stage = "media_retry",
                attempt = retry,
                max_attempts = self.media_retry.attempts,
                delay_ms = delay.as_millis() as u64,
                "Media process failed transiently; retrying"
            );
            // Backoff holds no media or CPU permit and observes cancellation every 20 ms.
            loop {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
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
