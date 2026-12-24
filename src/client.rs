//! Downloads the current catalog and its files from the Game API and the CDN.
mod assets;
mod catalog;
mod cdn;
mod fetch;
mod progress;
mod snapshot_api;

use crate::{download_config::Config, proxy};
pub use progress::Progress;
use sirius_asset_core::{identity::AppIdentity, Error};
use std::sync::Arc;
use tokio::sync::{watch, Semaphore};

pub struct CatalogClient {
    pub(crate) config: Config,
    http: reqwest::Client,
    cdn_http: reqwest::Client,
    service_download_gate: Option<Arc<Semaphore>>,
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
    pub(crate) fn set_download_progress(&mut self, sender: watch::Sender<Progress>) {
        self.download_progress = Some(sender);
    }
    pub(crate) fn set_service_download_gate(&mut self, gate: Arc<Semaphore>) {
        self.service_download_gate = Some(gate);
    }
    fn report_download(&self, completed: usize, total: Option<usize>, bytes: u64) {
        if let Some(sender) = &self.download_progress {
            sender.send_replace(Progress {
                completed: completed as u64,
                total: total.map(|n| n as u64),
                bytes,
            });
        }
    }
}
/// A response with any status but 200 is an error; redirects are never followed.
fn status(response: &reqwest::Response) -> Result<(), Error> {
    if response.status() == reqwest::StatusCode::OK {
        Ok(())
    } else {
        Err(Error::Status(response.status().as_u16()))
    }
}
async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Transport)? {
        if bytes.len() + chunk.len() > limit {
            return Err(Error::Size);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
