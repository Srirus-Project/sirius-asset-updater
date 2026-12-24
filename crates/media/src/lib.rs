//! FFmpeg work: processes, retries, arguments, encoder selection and checks. The `media-ffi` feature adds
//! the FFmpeg libraries as a second encoder. Owns the rsmpeg dependency.
//!
//! It writes only the files it is told to write and knows nothing of the export around it.
mod args;
mod backend;
mod check;
mod convert;
mod error;
#[cfg(feature = "media-ffi")]
mod ffi;
mod process;
mod retry;
#[cfg(test)]
mod tests;
mod wav;

pub use backend::Strategy;
pub use error::FfmpegError;
pub use process::Program;
pub use retry::Retry;
pub use wav::pcm_identity;

use sirius_asset_admission::context::Admission;
use std::{sync::atomic::AtomicUsize, time::Duration};

/// FFmpeg as one export may use it.
#[derive(Clone, Copy)]
pub struct Media<'a> {
    pub program: Program<'a>,
    /// For one command with its retries, or for one conversion with its fallback.
    pub timeout: Duration,
    pub retry: Retry,
    pub strategy: Strategy,
    pub admission: Admission<'a>,
    pub counters: &'a Counters,
}

/// What the summary of an export reports about its FFmpeg work.
#[derive(Default)]
pub struct Counters {
    pub ffi_conversions: AtomicUsize,
    pub fallbacks: AtomicUsize,
    pub retries: AtomicUsize,
}
