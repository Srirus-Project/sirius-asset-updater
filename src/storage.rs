//! Verified, region-scoped publication of retained Sirius exports.
mod backend;
mod config;
mod destination;
mod inventory;
mod journal_reader;
mod progress;
mod publish;
mod remote_check;
mod rules;
mod stable;
mod target;
mod template;
mod upload;
mod versioned;

pub use backend::{Backend, S3WriteOptions};
pub use config::{Config, Layout, Provider, ReleaseInfo};
pub use progress::UploadProgress;
pub use target::{Plan, Publication, StableCounts, Target};

pub(crate) use backend::{s3_operator, validate_backend};
pub(crate) use rules::secret;

use crate::region::Region;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    #[serde(default)]
    pub logging: Option<crate::application_log::Config>,
    pub input: PathBuf,
    pub region: Region,
    pub storage: Config,
}

#[cfg(test)]
mod tests;
