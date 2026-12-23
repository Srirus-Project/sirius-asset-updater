//! Which objects of an S3 backend are written with a public-read ACL.
use super::Backend;
use crate::Error;

pub(in crate::storage) struct PublicReadPolicy {
    all: bool,
    include: Vec<regex::Regex>,
    exclude: Vec<regex::Regex>,
}
impl PublicReadPolicy {
    pub(in crate::storage) fn of(backend: &Backend) -> Result<Self, Error> {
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
                include: vec![],
                exclude: vec![],
            }),
        }
    }
    /// Whether any object can match, before exclusions.
    pub(in crate::storage) fn selects(&self) -> bool {
        self.all || !self.include.is_empty()
    }
    pub(in crate::storage) fn matches(&self, path: &str) -> bool {
        (self.all || self.include.iter().any(|r| r.is_match(path)))
            && !self.exclude.iter().any(|r| r.is_match(path))
    }
}
fn acl_rules(patterns: &[String]) -> Result<Vec<regex::Regex>, Error> {
    if patterns.len() > 128 {
        return Err(Error::Config);
    }
    patterns
        .iter()
        .map(|pattern| {
            if pattern.trim().is_empty() || pattern.len() > 4096 {
                return Err(Error::Config);
            }
            regex::RegexBuilder::new(pattern)
                .size_limit(1024 * 1024)
                .build()
                .map_err(|_| Error::Config)
        })
        .collect()
}
