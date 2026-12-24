//! The client itself: its two HTTP clients and what a service adds to them.
use crate::{config::Config, progress::Progress, proxy};
use sirius_asset_catalog::Versions;
use sirius_asset_core::{identity::AppIdentity, Error};
use std::sync::Arc;
use tokio::sync::{watch, Semaphore};

/// Downloads the current release of one region as its configuration says.
pub struct CatalogClient {
    pub(crate) config: Config,
    /// For the Game API.
    pub(crate) http: reqwest::Client,
    /// For the CDN, which has its own proxy and protocol settings.
    pub(crate) cdn_http: reqwest::Client,
    /// Every request to the CDN holds one permit.
    pub(crate) service_download_gate: Option<Arc<Semaphore>>,
    download_progress: Option<watch::Sender<Progress>>,
}
impl CatalogClient {
    /// `identity` is what every request names as its sender.
    pub fn new(config: Config, identity: AppIdentity) -> Result<Self, Error> {
        config.validate()?;
        Self::build(config, identity)
    }
    /// Skips the validation. Only tests call this directly, because it allows a plaintext CDN.
    pub(crate) fn build(config: Config, identity: AppIdentity) -> Result<Self, Error> {
        let http = proxy::builder(&config.network, config.network.api_proxy.as_ref(), identity)?
            .build()
            .map_err(|_| Error::Transport)?;
        let cdn_http = proxy::cdn_builder(&config.network, identity)?
            .build()
            .map_err(|_| Error::Transport)?;
        Ok(Self {
            config,
            http,
            cdn_http,
            service_download_gate: None,
            download_progress: None,
        })
    }
    /// Changes the value of the channel at the start of a run, when its versions are known and after every
    /// batch of files.
    pub fn set_download_progress(&mut self, sender: watch::Sender<Progress>) {
        self.download_progress = Some(sender);
    }
    /// Lets several clients share a limit of requests to the CDN.
    pub fn set_service_download_gate(&mut self, gate: Arc<Semaphore>) {
        self.service_download_gate = Some(gate);
    }
    /// Nothing is known about a new run.
    pub(crate) fn report_start(&self) {
        self.report(|progress| *progress = Progress::default());
    }
    pub(crate) fn report_versions(&self, versions: Versions) {
        self.report(|progress| progress.versions = Some(versions));
    }
    pub(crate) fn report_download(&self, completed: usize, total: Option<usize>, bytes: u64) {
        self.report(|progress| {
            progress.completed = completed as u64;
            progress.total = total.map(|n| n as u64);
            progress.bytes = bytes;
        });
    }
    pub(crate) fn report_missing(&self, missing: usize) {
        self.report(|progress| progress.missing = missing as u64);
    }
    fn report(&self, change: impl FnOnce(&mut Progress)) {
        if let Some(sender) = &self.download_progress {
            sender.send_modify(change);
        }
    }
}
