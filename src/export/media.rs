//! FFmpeg work: processes, retries, arguments, encoder selection and checks. It writes only the files
//! it is told to write and knows nothing of the export around it.
mod args;
mod backend;
mod check;
mod convert;
mod error;
mod process;
mod retry;
#[cfg(test)]
mod tests;
mod wav;

use sirius_asset_admission::context::Admission;
use std::{path::Path, sync::atomic::AtomicUsize, time::Duration};

pub(super) use backend::Strategy;
pub(super) use error::FfmpegError;
pub(super) use retry::Retry;
pub(super) use wav::{pcm_identity, validate_wav};

/// FFmpeg as one export may use it.
#[derive(Clone, Copy)]
pub(super) struct Media<'a> {
    pub(super) ffmpeg: &'a Path,
    /// Environment variable with the decryption key, which no child process may inherit.
    pub(super) key_env: &'a str,
    /// For one command with its retries, or for one conversion with its fallback.
    pub(super) timeout: Duration,
    pub(super) retry: Retry,
    pub(super) strategy: Strategy,
    pub(super) admission: Admission<'a>,
    pub(super) counters: &'a Counters,
}

/// What the summary of an export reports about its FFmpeg work.
#[derive(Default)]
pub(super) struct Counters {
    pub(super) ffi_conversions: AtomicUsize,
    pub(super) fallbacks: AtomicUsize,
    pub(super) retries: AtomicUsize,
}
