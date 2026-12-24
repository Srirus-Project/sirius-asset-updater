//! What a configuration can change about the keys and the publication under them.
use serde::{Deserialize, Serialize};
use sirius_asset_core::Error;

const DEFAULT_STRIP_PREFIXES: [&str; 1] = ["Assets/AddressableResources"];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// Container prefixes removed before building keys; the first exact (case-sensitive) match
    /// wins and a container that would become empty keeps its full path.
    #[serde(default = "default_strip_prefixes")]
    pub strip_prefixes: Vec<String>,
    /// Lowercase every key (Unity containers mix case; lowercase keys cannot collide on
    /// case-insensitive consumers).
    #[serde(default = "default_true")]
    pub lowercase: bool,
    /// Delete keys listed in the previous manifest that this export no longer produces.
    #[serde(default)]
    pub prune: bool,
    /// Partial publication: up to this many failed resources are left out of an otherwise
    /// verified export; their previously published files stay and are carried into the new
    /// manifest. `0` (default) rejects any failure.
    #[serde(default)]
    pub max_failed_resources: usize,
}
fn default_strip_prefixes() -> Vec<String> {
    DEFAULT_STRIP_PREFIXES
        .iter()
        .map(|s| s.to_string())
        .collect()
}
fn default_true() -> bool {
    true
}
impl Default for Options {
    fn default() -> Self {
        Self {
            strip_prefixes: default_strip_prefixes(),
            lowercase: true,
            prune: false,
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
