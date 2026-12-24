//! Why a Unity object could not be read or a picture not be encoded. The texts reach operators through the
//! report of a resource.
use sirius_asset_core::Error;

#[derive(Debug, thiserror::Error)]
pub enum UnityError {
    /// The object breaks a rule of its format, or has no content that can be exported.
    #[error("{0}")]
    Format(&'static str),
    /// Reported by unity-rs.
    #[error("{0}")]
    Decoder(String),
    /// Reported by an image encoder that is not a part of unity-rs.
    #[error("{0}")]
    Encoder(String),
    /// A bundle or one of its dependencies could not be inspected.
    #[error("{0}")]
    File(#[from] std::io::Error),
    /// Fields that should be JSON are not, or could not be written as JSON.
    #[error("{0}")]
    Json(#[from] sonic_rs::Error),
    /// The files or the decoded content are larger than their limit.
    #[error("content exceeds the size limit")]
    Size,
    /// There is no name that is safe to use for an output file.
    #[error("missing or unsafe name")]
    Name,
    /// The options of an image format are out of range.
    #[error("invalid image options")]
    Options,
}
impl UnityError {
    pub(crate) fn decoder(error: impl std::fmt::Display) -> Self {
        Self::Decoder(error.to_string())
    }
}
impl From<UnityError> for Error {
    fn from(error: UnityError) -> Self {
        match error {
            UnityError::Size => Self::Size,
            UnityError::Name => Self::AssetPath,
            UnityError::Options => Self::Config,
            UnityError::Format(_)
            | UnityError::Decoder(_)
            | UnityError::Encoder(_)
            | UnityError::File(_)
            | UnityError::Json(_) => Self::Export(error.to_string()),
        }
    }
}
