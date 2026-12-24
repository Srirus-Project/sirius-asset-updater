//! Which CRI container a file is.
use crate::CriError;

/// The CRI container formats that game files use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Acb,
    Usm,
}
impl Container {
    pub fn of(bytes: &[u8]) -> Result<Self, CriError> {
        if bytes.starts_with(b"@UTF") {
            Ok(Self::Acb)
        } else if bytes.starts_with(b"CRID") {
            Ok(Self::Usm)
        } else {
            Err(CriError::Format("unknown CRI container"))
        }
    }
}
