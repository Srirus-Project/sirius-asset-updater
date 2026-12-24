//! Rules that give the pictures of some containers other formats, for example WebP for thumbnails.
use super::ImageFormats;
use crate::{outputs::kind, report::OutputRecord};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{
    pattern::{Limits, Patterns},
    Error,
};
use std::collections::BTreeSet;

const PATTERNS: Limits = Limits {
    patterns: 64,
    pattern_bytes: 1024,
    compiled_bytes: 1024 * 1024,
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageRule {
    /// Matched against the container path of a picture as Unity has it, but without the extension.
    pub pattern: String,
    /// The formats in place of the default ones.
    pub image: ImageFormats,
}

/// The checked rules of one export with their patterns compiled. The default has none.
#[derive(Clone, Debug, Default)]
pub struct ImageRules {
    rules: Vec<ImageRule>,
    patterns: Patterns,
}
impl ImageRules {
    pub fn new(rules: &[ImageRule]) -> Result<Self, Error> {
        let patterns: Vec<_> = rules.iter().map(|rule| rule.pattern.clone()).collect();
        // A second rule with the same pattern could never decide anything.
        let distinct: BTreeSet<_> = patterns.iter().collect();
        if distinct.len() != patterns.len() || patterns.iter().any(String::is_empty) {
            return Err(Error::Config);
        }
        for rule in rules {
            rule.image.validate()?;
        }
        Ok(Self {
            patterns: Patterns::compile(&patterns, &PATTERNS)?,
            rules: rules.to_vec(),
        })
    }
    /// The formats for the pictures of an object, or `None` for the default ones.
    pub fn formats(&self, container: Option<&str>) -> Option<&ImageFormats> {
        Some(&self.rules.get(self.decisive(container)?)?.image)
    }
    /// Position of the rule that decides, which is the first one that matches.
    fn decisive(&self, container: Option<&str>) -> Option<usize> {
        let path = container.filter(|path| !path.trim().is_empty())?;
        let path = path.replace('\\', "/");
        let rank = self.patterns.rank(without_extension(&path));
        (rank < self.rules.len()).then_some(rank)
    }
}

/// `Assets/dir/name.png` -> `Assets/dir/name`
fn without_extension(path: &str) -> &str {
    let name = path.rfind('/').map_or(0, |slash| slash + 1);
    match path[name..].rfind('.') {
        Some(dot) if dot > 0 => &path[..name + dot],
        _ => path,
    }
}

/// Finds the rules that have decided about no picture, from the records of an export. So it does not matter
/// whether a picture comes from the decoder or from a cache.
#[derive(Default)]
pub struct UnusedRules {
    rules: ImageRules,
    used: BTreeSet<usize>,
}
impl UnusedRules {
    pub fn new(rules: ImageRules) -> Self {
        Self {
            rules,
            used: BTreeSet::new(),
        }
    }
    pub fn record(&mut self, output: &OutputRecord) {
        if !kind::is_image(&output.kind) {
            return;
        }
        let object = output.object.as_ref();
        let container = object.and_then(|object| object.container.as_deref());
        self.used.extend(self.rules.decisive(container));
    }
    /// Their patterns, in the order of the rules.
    pub fn patterns(&self) -> Vec<String> {
        let rules = self.rules.rules.iter().enumerate();
        let unused = rules.filter(|(position, _)| !self.used.contains(position));
        unused.map(|(_, rule)| rule.pattern.clone()).collect()
    }
}

#[cfg(test)]
mod tests;
