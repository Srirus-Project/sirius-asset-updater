//! One FFmpeg child process, its environment and the classification of its failure.
use crate::{FfmpegError, Media};
use sirius_asset_core::{cancel, Error};
use std::{
    ffi::{OsStr, OsString},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

/// The variables that FFmpeg gets: where programs and temporary files are, the language, and what Windows
/// needs to start a process. The service may hold a secret in any other one.
const INHERITED: [&str; 14] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LANGUAGE",
    "TZ",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
];
/// Beginnings of further ones: the locale, the loader of shared libraries and the allocator.
const INHERITED_GROUPS: [&str; 5] = ["LC_", "LD_", "DYLD_", "MALLOC_", "MIMALLOC_"];

/// Windows does not tell capital letters from small ones.
fn is_inherited(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let begins = |group: &&str| {
        name.get(..group.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(group))
    };
    INHERITED
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
        || INHERITED_GROUPS.iter().any(begins)
}

/// The configured FFmpeg program.
#[derive(Clone, Copy)]
pub struct Program<'a> {
    pub path: &'a Path,
    /// Environment variable with the decryption key, which no child process may inherit, whatever its name is.
    pub key_env: &'a str,
}
impl Program<'_> {
    /// Fails unless the program starts and tells its version in time. That takes no permit, because it
    /// converts nothing.
    pub fn check(&self, timeout: Duration, cancel: &AtomicBool) -> Result<(), FfmpegError> {
        let mut child = self
            .command()
            .arg("-version")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        if !wait(&mut child, cancel, Instant::now() + timeout)?.success() {
            return Err(Error::Config.into());
        }
        Ok(())
    }
    /// The program without arguments, in the environment that every child gets.
    fn command(&self) -> Command {
        let mut command = Command::new(self.path);
        command
            .env_clear()
            .envs(std::env::vars_os().filter(|(name, _)| is_inherited(name)))
            .env_remove(self.key_env)
            .stdout(Stdio::null());
        command
    }
}
/// Waits for the end of the child. Cancellation and the deadline end it, and its process is gone
/// before they are reported.
fn wait(
    child: &mut Child,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<ExitStatus, FfmpegError> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if cancel::check(cancel).is_err() || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(FfmpegError::Stopped);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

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
        let status = wait(&mut child, self.admission.cancel, deadline)?;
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
    /// The program with `args`, reporting nothing but errors.
    fn command(&self, args: &[OsString]) -> Command {
        let mut command = self.program.command();
        command.args(["-v", "error", "-nostdin"]).args(args);
        command
    }
}

#[cfg(test)]
mod tests;
