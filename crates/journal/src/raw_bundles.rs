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

/// The number is for both lists together. The compiled size is the default of the regex crate.
const PATTERNS: Limits = Limits {
    patterns: 128,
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
    /// Also copy every downloadable bundle that a selected one needs, whatever the patterns say about it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub include_dependencies: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Alongside,
            include: vec![],
            exclude: vec![],
            output_prefix: "raw".into(),
            include_dependencies: false,
        }
    }
}
impl Config {
    /// Whether the export copies bundles and decodes nothing.
    pub fn only(&self) -> bool {
        self.mode == Mode::Only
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

/// Why an export copies a bundle. Its record says so if the export includes dependencies, because the
/// patterns do not explain all copies then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The patterns select it.
    Selected,
    /// They do not, but another copied bundle needs it.
    Dependency,
}

/// A checked [`Config`] with its patterns compiled. An export and a verification each make it once, before
/// their first bundle.
#[derive(Clone, Debug)]
pub struct Filter {
    config: Config,
    include: Patterns,
    exclude: Patterns,
}
impl Filter {
    pub fn new(config: &Config) -> Result<Self, Error> {
        let Config {
            include, exclude, ..
        } = config;
        if !safe_path(&config.output_prefix)
            || include.len() + exclude.len() > PATTERNS.patterns
            || include.iter().chain(exclude).any(String::is_empty)
        {
            return Err(Error::Config);
        }
        Ok(Self {
            include: Patterns::compile(include, &PATTERNS)?,
            exclude: Patterns::compile(exclude, &PATTERNS)?,
            config: config.clone(),
        })
    }
    pub fn config(&self) -> &Config {
        &self.config
    }
    /// What the record of a bundle says that is copied for this `reason`.
    pub fn recorded(&self, reason: Reason) -> Option<Reason> {
        self.config.include_dependencies.then_some(reason)
    }
    pub fn matches(&self, provider: Provider, path: &str) -> bool {
        provider != Provider::Cri && self.matches_path(path)
    }
    fn matches_path(&self, path: &str) -> bool {
        safe_path(path)
            && (self.include.is_empty() || self.include.matches(path))
            && !self.exclude.matches(path)
    }
}

/// Checks a successful resource of an export with the settings `raw`: without decoding there is one copy and
/// no object, and the reason of a copy is recorded exactly if the export includes dependencies.
pub(crate) fn check_resource(raw: Option<&Filter>, resource: &ResourceReport) -> Result<(), Error> {
    if raw.is_some_and(|raw| raw.config.only())
        && (resource.outputs.len() != 1
            || resource.objects != 0
            || resource.selected_objects != 0
            || resource.skipped_objects != 0)
    {
        return Err(Error::Verification);
    }
    let reasons = raw.is_some_and(|raw| raw.config.include_dependencies);
    let copied = resource.outputs.iter().any(|output| output.kind == KIND);
    if resource.raw_bundle.is_some() != (reasons && copied) {
        return Err(Error::Verification);
    }
    Ok(())
}
/// Checks one output of such a resource: a copy is a selected source or a recorded dependency under its own
/// path and with its own digest, and without decoding there is nothing else.
pub(crate) fn check_output(
    raw: Option<&Filter>,
    resource: &ResourceReport,
    output: &OutputRecord,
) -> Result<(), Error> {
    if output.kind != KIND {
        return if raw.is_some_and(|raw| raw.config.only()) {
            Err(Error::Verification)
        } else {
            Ok(())
        };
    }
    let raw = raw.ok_or(Error::Verification)?;
    let selected = resource.raw_bundle != Some(Reason::Dependency);
    if raw.matches_path(&resource.source) != selected
        || output.path != raw.config.output_path(&resource.source)?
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
    use crate::report::ObjectIdentity;

    #[test]
    fn filters_are_native_path_based_and_reject_unsafe_configuration() {
        let c: Config = yaml_serde::from_str("include: ['^music/']\nexclude: ['debug']").unwrap();
        let filter = Filter::new(&c).unwrap();
        assert!(filter.matches(Provider::UnityBundle, "music/a.bundle"));
        assert!(filter.matches(Provider::EncryptedBundle, "music/a.bundle"));
        assert!(!filter.matches(Provider::Cri, "music/a.bundle"));
        assert!(!filter.matches(Provider::UnityBundle, "music/debug.bundle"));
        assert!(!filter.matches(Provider::UnityBundle, "other/a.bundle"));
        for path in [
            "/absolute",
            "../escape",
            "a/../b",
            "a//b",
            "a\\b",
            "",
            "x:y",
        ] {
            assert!(Filter::new(&Config {
                output_prefix: path.into(),
                ..Default::default()
            })
            .is_err());
            assert!(c.output_path(path).is_err());
        }
        for yaml in ["include: ['(']", "exclude: ['']"] {
            assert!(Filter::new(&yaml_serde::from_str(yaml).unwrap()).is_err());
        }
        assert!(yaml_serde::from_str::<Config>("mode: discard").is_err());
    }

    #[test]
    fn number_length_and_size_of_patterns_are_limited() {
        let filter = |include: usize, exclude: usize, pattern: &str| {
            Filter::new(&Config {
                include: vec![pattern.into(); include],
                exclude: vec![pattern.into(); exclude],
                ..Default::default()
            })
        };
        filter(128, 0, "a").unwrap();
        assert!(filter(128, 1, "a").is_err());
        assert!(filter(1, 128, "a").is_err());
        filter(1, 0, &"a".repeat(4096)).unwrap();
        assert!(filter(1, 0, &"a".repeat(4097)).is_err());
        filter(0, 1, r"\d{100}").unwrap();
        assert!(filter(0, 1, r"(\w{100}){100}").is_err());
    }

    /// A successful resource with one copy and nothing else, as [`Mode::Only`] requires.
    fn copied(config: &Config, source: &str) -> ResourceReport {
        ResourceReport {
            source: source.into(),
            source_sha256: "a".into(),
            outputs: vec![OutputRecord {
                path: config.output_path(source).unwrap(),
                kind: KIND.into(),
                bytes: 1,
                sha256: "a".into(),
                object: None,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn without_decoding_a_resource_is_one_copy_without_objects() {
        let alongside = Config::default();
        let only = Config {
            mode: Mode::Only,
            ..Default::default()
        };
        assert!(only.only() && !alongside.only());
        let report = copied(&only, "a.bundle");
        let [alongside, only] = [alongside, only].map(|config| Filter::new(&config).unwrap());
        check_resource(Some(&only), &report).unwrap();
        let mut others = vec![report.clone(); 5];
        others[0].outputs.clear();
        others[1].outputs.push(report.outputs[0].clone());
        others[2].objects = 1;
        others[3].selected_objects = 1;
        others[4].skipped_objects = 1;
        for other in &others {
            assert!(check_resource(Some(&only), other).is_err());
            check_resource(Some(&alongside), other).unwrap();
            check_resource(None, other).unwrap();
        }
        let mut decoded = report.outputs[0].clone();
        decoded.kind = "image_png".into();
        assert!(check_output(Some(&only), &report, &decoded).is_err());
        check_output(Some(&alongside), &report, &decoded).unwrap();
        check_output(None, &report, &decoded).unwrap();
    }

    #[test]
    fn a_copy_is_a_selected_source_with_its_own_path_and_digest() {
        let config: Config = yaml_serde::from_str("exclude: [debug]\noutput_prefix: kept").unwrap();
        let report = copied(&config, "music/a.bundle");
        let copy = &report.outputs[0];
        assert_eq!(copy.path, "kept/music/a.bundle");
        let filter = Filter::new(&config).unwrap();
        check_output(Some(&filter), &report, copy).unwrap();
        assert!(check_output(None, &report, copy).is_err());
        let excluded = copied(&config, "music/debug.bundle");
        assert!(check_output(Some(&filter), &excluded, &excluded.outputs[0]).is_err());
        let mut others = vec![copy.clone(); 3];
        others[0].path = "raw/music/a.bundle".into();
        others[1].sha256 = "b".into();
        others[2].object = Some(ObjectIdentity {
            source_file: "b.bundle::CAB".into(),
            path_id: 1,
            class_id: 142,
            name: None,
            container: None,
        });
        for other in &others {
            assert!(check_output(Some(&filter), &report, other).is_err());
        }
    }

    #[test]
    fn the_reason_of_a_copy_is_recorded_and_agrees_with_the_patterns() {
        let config = |include_dependencies| Config {
            exclude: vec!["shared".into()],
            include_dependencies,
            ..Default::default()
        };
        let [without, with] = [false, true].map(|d| Filter::new(&config(d)).unwrap());
        assert_eq!(without.recorded(Reason::Dependency), None);
        assert_eq!(with.recorded(Reason::Selected), Some(Reason::Selected));
        let accepts = |filter: &Filter, source: &str, reason: Option<Reason>| {
            let mut report = copied(filter.config(), source);
            report.raw_bundle = reason;
            check_resource(Some(filter), &report)
                .and_then(|()| check_output(Some(filter), &report, &report.outputs[0]))
                .is_ok()
        };
        let reasons = [None, Some(Reason::Selected), Some(Reason::Dependency)];
        for (filter, source, accepted) in [
            (&without, "a.bundle", [true, false, false]),
            (&without, "shared.bundle", [false, false, false]),
            (&with, "a.bundle", [false, true, false]),
            (&with, "shared.bundle", [false, false, true]),
        ] {
            let found = reasons.map(|reason| accepts(filter, source, reason));
            assert_eq!(found, accepted, "{source}");
        }
        // Without a copy there is nothing to explain.
        let mut decoded = copied(with.config(), "shared.bundle");
        decoded.outputs[0].kind = "image_png".into();
        check_resource(Some(&with), &decoded).unwrap();
        decoded.raw_bundle = Some(Reason::Dependency);
        assert!(check_resource(Some(&with), &decoded).is_err());
        assert!(check_resource(None, &decoded).is_err());
    }
}
