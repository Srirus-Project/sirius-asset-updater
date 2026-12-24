//! What a caller can change about the keys.
use sirius_asset_core::Error;

#[derive(Clone, Debug)]
pub struct Options {
    /// Container prefixes removed before building keys; the first exact (case-sensitive) match
    /// wins and a container that would become empty keeps its full path.
    pub strip_prefixes: Vec<String>,
    /// Lowercase every key (Unity containers mix case; lowercase keys cannot collide on
    /// case-insensitive consumers).
    pub lowercase: bool,
    /// Partial publication: up to this many failed resources are left out of an otherwise
    /// verified export; their previously published files stay and are carried into the new
    /// manifest. `0` (default) rejects any failure.
    pub max_failed_resources: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            strip_prefixes: vec!["Assets/AddressableResources".into()],
            lowercase: true,
            max_failed_resources: 0,
        }
    }
}
impl Options {
    pub fn validate(&self) -> Result<(), Error> {
        if self.strip_prefixes.len() > 16
            || self
                .strip_prefixes
                .iter()
                .any(|p| p.trim_matches('/').is_empty() || p.len() > 256 || p.contains('\\'))
        {
            return Err(Error::Config);
        }
        Ok(())
    }
}
