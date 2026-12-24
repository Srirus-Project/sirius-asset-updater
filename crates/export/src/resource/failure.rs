//! Failure of a decoding step that a movie may answer with a second attempt.
use sirius_asset_core::Error;
use sirius_asset_cri::CriError;
use sirius_asset_media::FfmpegError;

/// Keeps FFmpeg failures apart: they show whether a movie was decrypted with the wrong mask.
#[derive(Debug)]
pub(super) enum Failure {
    Ffmpeg(FfmpegError),
    Other(Error),
}
impl From<FfmpegError> for Failure {
    fn from(error: FfmpegError) -> Self {
        Self::Ffmpeg(error)
    }
}
impl From<CriError> for Failure {
    fn from(error: CriError) -> Self {
        Self::Other(error.into())
    }
}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Other(error)
    }
}
impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Ffmpeg(error) => error.into(),
            Failure::Other(error) => error,
        }
    }
}
