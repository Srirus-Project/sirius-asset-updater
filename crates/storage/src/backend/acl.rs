//! Which objects of an S3 backend are written with a public-read ACL.
use super::Backend;
use sirius_asset_core::{
    pattern::{Limits, Patterns},
    Error,
};

const RULES: Limits = Limits {
    patterns: 128,
    pattern_bytes: 4096,
    compiled_bytes: 1024 * 1024,
};

pub(crate) struct PublicReadPolicy {
    all: bool,
    include: Patterns,
    exclude: Patterns,
}
impl PublicReadPolicy {
    pub(crate) fn of(backend: &Backend) -> Result<Self, Error> {
        match backend {
            Backend::S3 {
                write_options,
                public_read,
                public_read_include,
                public_read_exclude,
                ..
            } => Ok(Self {
                all: *public_read || write_options.public_acl().is_some(),
                include: acl_rules(public_read_include)?,
                exclude: acl_rules(public_read_exclude)?,
            }),
            Backend::Local { .. } => Ok(Self {
                all: false,
                include: acl_rules(&[])?,
                exclude: acl_rules(&[])?,
            }),
        }
    }
    /// Whether any object can match, before exclusions.
    pub(crate) fn selects(&self) -> bool {
        self.all || !self.include.is_empty()
    }
    pub(crate) fn matches(&self, path: &str) -> bool {
        (self.all || self.include.matches(path)) && !self.exclude.matches(path)
    }
}
fn acl_rules(patterns: &[String]) -> Result<Patterns, Error> {
    if patterns.iter().any(|pattern| pattern.trim().is_empty()) {
        return Err(Error::Config);
    }
    Patterns::compile(patterns, &RULES)
}
