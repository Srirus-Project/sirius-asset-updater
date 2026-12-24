//! One FFmpeg child process and the classification of its failure.
use crate::{FfmpegError, Media};
use std::{
    ffi::OsString,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// Why one attempt failed: only `Transient` failures are eligible for another one.
pub(crate) enum AttemptError {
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
    matches!(
        error.kind(),
        ErrorKind::ExecutableFileBusy
            | ErrorKind::Interrupted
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
    /// Runs the program once, with a media slot and CPU until its process is gone.
    pub(crate) fn attempt(&self, args: &[OsString], deadline: Instant) -> Result<(), AttemptError> {
        let _permit = self.admission.media_until(deadline)?;
        let _cpu = self.admission.cpu_until(deadline)?;
        let stderr = tempfile::tempfile()?;
        let mut child = self
            .command(args)
            .stderr(stderr.try_clone()?)
            .spawn()
            .map_err(|e| {
                if transient_spawn_error(&e) {
                    AttemptError::Transient(e.into())
                } else {
                    AttemptError::Final(e.into())
                }
            })?;
        let status = self.wait(&mut child, deadline)?;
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
    /// The program with `args`, reporting nothing but errors, and without the decryption key.
    fn command(&self, args: &[OsString]) -> Command {
        let mut command = Command::new(self.ffmpeg);
        command
            .env_remove(self.key_env)
            .args(["-v", "error", "-nostdin"])
            .args(args)
            .stdout(Stdio::null());
        command
    }
    /// Waits for the end of the child. Cancellation and the deadline end it, and its process is gone
    /// before they are reported.
    fn wait(&self, child: &mut Child, deadline: Instant) -> Result<ExitStatus, FfmpegError> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            if self.admission.is_cancelled() || Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FfmpegError::Stopped);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests;
