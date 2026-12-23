//! Why FFmpeg work failed. The texts reach operators through the report of a resource.
use crate::Error;
use std::process::ExitStatus;

#[derive(Debug, thiserror::Error)]
pub(in crate::export) enum FfmpegError {
    /// FFmpeg ran, and it failed or complained.
    #[error("media decode: {status}: {diagnostic}")]
    Failed {
        status: ExitStatus,
        diagnostic: String,
    },
    #[error("video frame count mismatch: declared {declared:?}, decoded {decoded:?}")]
    FrameCount {
        declared: Option<u64>,
        decoded: Option<u64>,
    },
    /// A running process was killed.
    #[error("media decoder cancelled or timed out")]
    Stopped,
    #[cfg(feature = "media-ffi")]
    #[error("media conversion timed out")]
    LibraryTimeout,
    #[cfg(feature = "media-ffi")]
    #[error("FFI media conversion failed")]
    Library,
    #[error("invalid PCM WAV output")]
    Wav,
    #[error("ADX decoded PCM length or format mismatch")]
    AdxSamples,
    #[error("FLAC PCM roundtrip mismatch")]
    FlacSamples,
    #[error("MP3 requires nonempty mono/stereo PCM")]
    Mp3Channels,
    #[error("MP3 sample rate is unsupported without resampling")]
    Mp3Rate,
    #[error("MP3 channel/rate/duration verification failed")]
    Mp3Samples,
    #[error(transparent)]
    File(#[from] std::io::Error),
    /// Not a matter of FFmpeg: no admission, cancelled, wrong configuration.
    #[error(transparent)]
    Other(#[from] Error),
}
impl FfmpegError {
    /// Whether FFmpeg could not make sense of the data. A stream that was decrypted with the wrong
    /// mask looks like this.
    pub(in crate::export) fn is_bad_data(&self) -> bool {
        matches!(self, Self::Failed { .. } | Self::FrameCount { .. })
    }
}
impl From<FfmpegError> for Error {
    fn from(error: FfmpegError) -> Self {
        match error {
            FfmpegError::Other(error) => error,
            error => Self::Export(error.to_string()),
        }
    }
}
