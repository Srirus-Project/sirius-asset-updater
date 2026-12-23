//! One FFmpeg child process and the classification of its failure.
use crate::{
    export::{err, ExportConfig},
    Error,
};
use std::process::{Command, Stdio};

/// Outcome of one FFmpeg attempt: only `Transient` failures are eligible for `media_retry`.
pub(super) enum MediaFailure {
    Transient(Error),
    Final(Error),
}
/// Spawn errors the original updater retried (`sekai-asset-pipeline/src/media.rs:517-535`).
fn transient_spawn_error(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    #[cfg(unix)]
    let executable_busy = error.raw_os_error() == Some(libc::ETXTBSY);
    #[cfg(not(unix))]
    let executable_busy = false;
    executable_busy
        || matches!(
            error.kind(),
            ErrorKind::Interrupted
                | ErrorKind::TimedOut
                | ErrorKind::WouldBlock
                | ErrorKind::BrokenPipe
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::ConnectionRefused
        )
}
/// Exit status or diagnostic markers the original treated as transient
/// (`sekai-asset-pipeline/src/media.rs:537-555`); deterministic decode/codec errors fail at once.
fn transient_media_failure(status: &str, diagnostic: &str) -> bool {
    const MARKERS: &[&str] = &[
        "timed out",
        "timeout",
        "connection reset",
        "connection refused",
        "connection aborted",
        "temporarily unavailable",
        "broken pipe",
        "i/o error",
        "input/output error",
        "signal",
        "killed",
    ];
    let haystack = format!("{status} {diagnostic}").to_lowercase();
    MARKERS.iter().any(|marker| haystack.contains(marker))
}
impl ExportConfig {
    pub(super) fn ffmpeg_attempt(
        &self,
        args: &[std::ffi::OsString],
        deadline: std::time::Instant,
    ) -> Result<(), MediaFailure> {
        let _permit = self
            .admission()
            .media_until(deadline)
            .map_err(MediaFailure::Final)?;
        let _cpu = self
            .admission()
            .cpu_until(deadline)
            .map_err(MediaFailure::Final)?;
        let fatal = |e: std::io::Error| MediaFailure::Final(err(e));
        let stderr = tempfile::tempfile().map_err(fatal)?;
        let mut child = Command::new(&self.ffmpeg)
            .env_remove(&self.cri_key_env)
            .args(["-v", "error", "-nostdin"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(stderr.try_clone().map_err(fatal)?)
            .spawn()
            .map_err(|e| {
                if transient_spawn_error(&e) {
                    MediaFailure::Transient(err(e))
                } else {
                    MediaFailure::Final(err(e))
                }
            })?;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(fatal)? {
                break status;
            }
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed)
                || std::time::Instant::now() >= deadline
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err(MediaFailure::Final(err(
                    "media decoder cancelled or timed out",
                )));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        use std::io::{Read, Seek, SeekFrom};
        let mut stderr = stderr;
        stderr.seek(SeekFrom::Start(0)).map_err(fatal)?;
        let mut diagnostic = String::new();
        stderr
            .take(8192)
            .read_to_string(&mut diagnostic)
            .map_err(fatal)?;
        if !status.success() || !diagnostic.is_empty() {
            let transient = transient_media_failure(&status.to_string(), &diagnostic);
            let error = err(format!("media decode: {status}: {diagnostic}"));
            return Err(if transient {
                MediaFailure::Transient(error)
            } else {
                MediaFailure::Final(error)
            });
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests;
