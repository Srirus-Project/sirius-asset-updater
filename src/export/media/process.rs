//! One FFmpeg child process and the classification of its failure.
use super::{FfmpegError, Media};
use std::process::{Command, Stdio};

/// Why one attempt failed: only `Transient` failures are eligible for another one.
pub(super) enum AttemptError {
    Transient(FfmpegError),
    Final(FfmpegError),
}
impl<E: Into<FfmpegError>> From<E> for AttemptError {
    fn from(error: E) -> Self {
        Self::Final(error.into())
    }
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
impl Media<'_> {
    pub(super) fn attempt(
        &self,
        args: &[std::ffi::OsString],
        deadline: std::time::Instant,
    ) -> Result<(), AttemptError> {
        let _permit = self.admission.media_until(deadline)?;
        let _cpu = self.admission.cpu_until(deadline)?;
        let stderr = tempfile::tempfile()?;
        let mut child = Command::new(self.ffmpeg)
            .env_remove(self.key_env)
            .args(["-v", "error", "-nostdin"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(stderr.try_clone()?)
            .spawn()
            .map_err(|e| {
                if transient_spawn_error(&e) {
                    AttemptError::Transient(e.into())
                } else {
                    AttemptError::Final(e.into())
                }
            })?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if self.admission.is_cancelled() || std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FfmpegError::Stopped.into());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        use std::io::{Read, Seek, SeekFrom};
        let mut stderr = stderr;
        stderr.seek(SeekFrom::Start(0))?;
        let mut diagnostic = String::new();
        stderr.take(8192).read_to_string(&mut diagnostic)?;
        if !status.success() || !diagnostic.is_empty() {
            let transient = transient_media_failure(&status.to_string(), &diagnostic);
            let error = FfmpegError::Failed { status, diagnostic };
            return Err(if transient {
                AttemptError::Transient(error)
            } else {
                AttemptError::Final(error)
            });
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests;
