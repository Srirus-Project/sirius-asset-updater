//! Publishes verified exports to local directories and S3. Owns the OpenDAL and reqsign dependencies.
//!
//! A [`Config`] names the providers and their limits. Each provider keeps its objects in a [`Backend`] and
//! arranges them in a [`Layout`]. Every object is read back and compared after it is written. The same
//! backends give other parts of the program one bounded object at a time, see [`remote_object`].
mod backend;
mod config;
mod destination;
mod inventory;
mod journal_reader;
mod overlap;
mod progress;
mod publish;
mod remote_check;
pub mod remote_object;
mod runtime;
mod stable;
mod target;
mod template;
mod upload;
mod versioned;

pub use backend::{AssumeRole, Backend, CredentialsFile, S3WriteOptions};
pub use config::{Config, Layout, Provider};
pub use overlap::StableTarget;
pub use progress::UploadProgress;
pub use runtime::{PublishRuntime, ReleaseInfo};
pub use target::{Plan, Publication, StableCounts, Target};

#[cfg(test)]
mod tests;
