//! Rules for configured names and for the environment variables that hold secrets.
use crate::Error;

pub(super) fn component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
pub(crate) fn secret(name: &str) -> Result<String, Error> {
    if name.is_empty()
        || name.len() > 256
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(Error::Config);
    }
    let value = std::env::var(name).map_err(|_| Error::Secret)?;
    if value.trim().is_empty() || value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(Error::Secret);
    }
    Ok(value)
}
