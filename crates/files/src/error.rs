//! Why a file could not be copied or hashed.
use sirius_asset_core::Error;
use std::{fmt, io};

/// Callers tell these apart, because the same finding is a cache miss in one place and a failed
/// verification in another. No variant names the file.
#[derive(Debug)]
pub enum FileError {
    Io(io::Error),
    /// More bytes than allowed.
    TooLong,
    /// Not the file that was expected: another size, or written to while it was read.
    Changed,
    Cancelled,
}
impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "file operation failed: {error}"),
            Self::TooLong => f.write_str("more bytes than allowed"),
            Self::Changed => f.write_str("the file is not the expected one"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}
impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<FileError> for Error {
    fn from(error: FileError) -> Self {
        match error {
            FileError::Io(_) => Self::Io,
            FileError::TooLong => Self::Size,
            FileError::Changed => Self::Verification,
            FileError::Cancelled => Self::Cancelled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_has_a_project_error() {
        let io = || io::Error::other("disk");
        for (reason, code) in [
            (FileError::Io(io()), "io_failed"),
            (FileError::TooLong, "size_limit"),
            (FileError::Changed, "verification_failed"),
            (FileError::Cancelled, "cancelled"),
        ] {
            assert_eq!(Error::from(reason).code(), code);
        }
        let error = FileError::from(io());
        assert_eq!(error.to_string(), "file operation failed: disk");
        assert!(std::error::Error::source(&error).is_some());
    }
}
