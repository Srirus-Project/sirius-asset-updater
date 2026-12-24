//! Where stable layouts keep their keys, and which of these places overlap. A stable tree has one manifest and
//! changes in place. Two trees in one place, or one inside the other, would replace and prune each other's
//! files. Every versioned tree has a name of its own, so it needs no check.
use super::{
    backend::Backend,
    config::{Config, Provider},
};
use sirius_asset_core::{region::Region, Error};
use std::{
    fmt,
    path::{Component, Path, PathBuf},
};

/// The place of one stable tree. Its text names the provider and the prefix, but no directory and no endpoint.
pub struct StableTarget {
    provider: String,
    prefix: String,
    /// Endpoint and bucket; empty for a local directory.
    store: String,
    /// The prefix in the bucket, or a directory with all links resolved.
    path: PathBuf,
}
impl Config {
    /// The stable trees that this configuration has for `region`, unless two of them overlap. Local
    /// directories are looked up, but nothing is created or written.
    pub fn stable_targets(&self, region: Region) -> Result<Vec<StableTarget>, Error> {
        let mut targets: Vec<StableTarget> = Vec::new();
        for provider in &self.resolved(region)?.providers {
            if provider.layout.stable().is_none() {
                continue;
            }
            let target = StableTarget::of(provider)?;
            for other in &targets {
                if let Some(relation) = target.overlap(other) {
                    let text = format!("{target} {relation} {other}");
                    return Err(Error::TargetOverlap(text));
                }
            }
            targets.push(target);
        }
        Ok(targets)
    }
}
impl StableTarget {
    /// `provider` belongs to a resolved configuration.
    fn of(provider: &Provider) -> Result<Self, Error> {
        let prefix: PathBuf = provider.prefix.split('/').collect();
        let (store, path) = match &provider.backend {
            Backend::Local { directory } => {
                let path = std::path::absolute(directory.join(prefix)).map_err(|_| Error::Io)?;
                (String::new(), without_links(&path))
            }
            Backend::S3 {
                endpoint, bucket, ..
            } => {
                let endpoint = reqwest::Url::parse(endpoint).map_err(|_| Error::Config)?;
                let origin = endpoint.origin().ascii_serialization();
                (format!("{origin}/{bucket}"), prefix)
            }
        };
        Ok(Self {
            provider: provider.name.clone(),
            prefix: provider.prefix.clone(),
            store,
            path,
        })
    }
    /// What `self` is to `other` if the trees overlap, in words for an error.
    pub fn overlap(&self, other: &Self) -> Option<&'static str> {
        if self.store != other.store {
            None
        } else if self.path == other.path {
            Some("has the same place as")
        } else if self.path.starts_with(&other.path) {
            Some("lies inside")
        } else if other.path.starts_with(&self.path) {
            Some("contains")
        } else {
            None
        }
    }
}
impl fmt::Display for StableTarget {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "provider {:?} (prefix {:?})", self.provider, self.prefix)
    }
}
/// The absolute `path` with the links resolved in the part of it that exists. What does not exist yet will be
/// directories and no links.
fn without_links(path: &Path) -> PathBuf {
    let mut place = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            place.pop();
        } else {
            place.push(part);
        }
        // On Windows a drive alone would be its current directory.
        if place.has_root() {
            place = place.canonicalize().unwrap_or(place);
        }
    }
    place
}
