//! Raw bundles: verified, decrypted Unity bundles that an export publishes unchanged. This module alone decides
//! which bundles those are, where a copy goes and what a resource may record about it.
use crate::report::{OutputRecord, ResourceReport};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{
    pattern::{Limits, Patterns},
    provider::Provider,
    Error,
};
use sirius_asset_files::path::is_raw_bundle_path as safe_path;

/// Kind of the output record of a copied bundle.
pub const KIND: &str = "raw_bundle";

/// Patterns of both lists together.
const MAX_PATTERNS: usize = 128;
/// Limits of each pattern. The compiled size is the default of the regex crate.
const PATTERN: Limits = Limits {
    patterns: 1,
    pattern_bytes: 4096,
    compiled_bytes: 10 * 1024 * 1024,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Alongside,
    Only,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub mode: Mode,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub output_prefix: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Alongside,
            include: vec![],
            exclude: vec![],
            output_prefix: "raw".into(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), Error> {
        if !safe_path(&self.output_prefix) || self.include.len() + self.exclude.len() > MAX_PATTERNS
        {
            return Err(Error::Config);
        }
        for pattern in self.include.iter().chain(&self.exclude) {
            if pattern.is_empty() {
                return Err(Error::Config);
            }
            compile(pattern)?;
        }
        Ok(())
    }
    /// Whether the export copies bundles and decodes nothing.
    pub fn only(&self) -> bool {
        self.mode == Mode::Only
    }
    pub fn matches(&self, provider: Provider, path: &str) -> bool {
        provider != Provider::Cri && self.matches_path(path)
    }
    fn matches_path(&self, path: &str) -> bool {
        let matches = |pattern: &String| compile(pattern).is_ok_and(|p| p.matches(path));
        safe_path(path)
            && (self.include.is_empty() || self.include.iter().any(matches))
            && !self.exclude.iter().any(matches)
    }
    /// Path of the copy of the bundle `path`, relative to the directory of its resource.
    pub fn output_path(&self, path: &str) -> Result<String, Error> {
        if !safe_path(path)
            || !safe_path(&self.output_prefix)
            || path.len() + self.output_prefix.len() + 1 > 4096
        {
            return Err(Error::AssetPath);
        }
        Ok(format!("{}/{}", self.output_prefix, path))
    }
}
fn compile(pattern: &String) -> Result<Patterns, Error> {
    Patterns::compile(std::slice::from_ref(pattern), &PATTERN)
}

/// Checks a successful resource of an export with the settings `raw`: without decoding there is one copy and
/// no object.
pub(crate) fn check_resource(raw: Option<&Config>, resource: &ResourceReport) -> Result<(), Error> {
    if raw.is_some_and(Config::only)
        && (resource.outputs.len() != 1
            || resource.objects != 0
            || resource.selected_objects != 0
            || resource.skipped_objects != 0)
    {
        return Err(Error::Verification);
    }
    Ok(())
}
/// Checks one output of such a resource: a copy is a selected source under its own path and with its own
/// digest, and without decoding there is nothing else.
pub(crate) fn check_output(
    raw: Option<&Config>,
    resource: &ResourceReport,
    output: &OutputRecord,
) -> Result<(), Error> {
    if output.kind != KIND {
        return if raw.is_some_and(Config::only) {
            Err(Error::Verification)
        } else {
            Ok(())
        };
    }
    let raw = raw.ok_or(Error::Verification)?;
    if !raw.matches_path(&resource.source)
        || output.path != raw.output_path(&resource.source)?
        || output.sha256 != resource.source_sha256
        || output.object.is_some()
    {
        return Err(Error::Verification);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_are_native_path_based_and_reject_unsafe_configuration() {
        let c: Config = yaml_serde::from_str("include: ['^music/']\nexclude: ['debug']").unwrap();
        c.validate().unwrap();
        assert!(c.matches(Provider::UnityBundle, "music/a.bundle"));
        assert!(c.matches(Provider::EncryptedBundle, "music/a.bundle"));
        assert!(!c.matches(Provider::Cri, "music/a.bundle"));
        assert!(!c.matches(Provider::UnityBundle, "music/debug.bundle"));
        assert!(!c.matches(Provider::UnityBundle, "other/a.bundle"));
        for path in [
            "/absolute",
            "../escape",
            "a/../b",
            "a//b",
            "a\\b",
            "",
            "x:y",
        ] {
            assert!(Config {
                output_prefix: path.into(),
                ..Default::default()
            }
            .validate()
            .is_err());
            assert!(c.output_path(path).is_err());
        }
        for yaml in ["include: ['(']", "exclude: ['']"] {
            assert!(yaml_serde::from_str::<Config>(yaml)
                .unwrap()
                .validate()
                .is_err());
        }
        assert!(yaml_serde::from_str::<Config>("mode: discard").is_err());
    }
}
