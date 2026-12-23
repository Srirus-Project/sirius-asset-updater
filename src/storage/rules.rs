//! Rules for configured names and for the environment variables that hold secrets.
pub(crate) use sirius_asset_core::secret::storage as secret;

pub(super) fn component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
