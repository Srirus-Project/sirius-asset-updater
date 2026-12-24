//! Why logging cannot start.
use crate::InvalidOutput;
use std::fmt;

/// The application log cannot be used as it is configured. The text goes to the terminal, so it
/// names neither the setting nor the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidConfig;
impl fmt::Display for InvalidConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid application log configuration")
    }
}
impl std::error::Error for InvalidConfig {}
impl From<InvalidOutput> for InvalidConfig {
    fn from(_: InvalidOutput) -> Self {
        Self
    }
}
