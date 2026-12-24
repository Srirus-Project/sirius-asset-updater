//! What the process adds to a storage configuration when it publishes.
use super::config::Config;
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::Semaphore;

/// The default is a process that publishes one export and knows nothing about its origin.
#[derive(Clone, Default)]
pub struct PublishRuntime {
    /// Permits for uploads that all publications of the process share.
    pub upload_gate: Option<Arc<Semaphore>>,
    /// Catalog identity of the export, recorded in `version.json` of a stable layout.
    pub release: Option<ReleaseInfo>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct ReleaseInfo {
    pub resource_version: String,
    pub platform_hash: String,
    pub catalog_sha256: String,
}

/// Executes a configuration. Its methods are next to the layouts and the upload.
pub(super) struct Publisher<'a> {
    pub(super) config: &'a Config,
    pub(super) runtime: &'a PublishRuntime,
}
