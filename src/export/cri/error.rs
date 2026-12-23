//! Why CRI data could not be read. The texts reach operators through the report of a resource.
use crate::Error;

#[derive(Debug, thiserror::Error)]
pub(in crate::export) enum CriError {
    /// The data breaks a rule of its format, or uses a part of it that is not supported.
    #[error("{0}")]
    Format(&'static str),
    /// Reported by cridecoder.
    #[error("{0}")]
    Decoder(String),
}
impl CriError {
    pub(super) fn decoder(error: impl std::fmt::Display) -> Self {
        Self::Decoder(error.to_string())
    }
}
impl From<CriError> for Error {
    fn from(error: CriError) -> Self {
        Self::Export(error.to_string())
    }
}
