//! One request to the CDN: credentials, the service-wide gate, the deadline and the size limit.
use crate::{response::status, CatalogClient};
use sirius_asset_catalog::CdnAuthorization;
use sirius_asset_core::{secret, Error};
use sirius_asset_files::{
    digest::{Digested, Meter},
    staged,
};
use std::{future::Future, path::Path, time::Duration};
use tokio::io::AsyncWriteExt;

/// Basic (username, password) for a CDN root, or `None` when the root is anonymous.
pub(crate) type CdnCredentials = Option<(String, String)>;

impl CatalogClient {
    /// Basic credentials for `root`, or `None` for an anonymous (`none`) root.
    pub(crate) fn cdn_credentials(&self, root: &str) -> Result<CdnCredentials, Error> {
        let auth = self.config.cdn_roots.get(root).ok_or(Error::Snapshot)?;
        Ok(match auth.authorization {
            CdnAuthorization::Basic => Some((
                secret::present(&auth.username_env)?,
                secret::present(&auth.credential_env)?,
            )),
            CdnAuthorization::None => None,
        })
    }
    /// Runs one attempt within the download deadline, which includes the wait for the service-wide gate.
    pub(crate) async fn cdn_attempt<T>(
        &self,
        operation: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, Error> {
        tokio::time::timeout(
            Duration::from_millis(self.config.network.download_timeout_ms),
            async {
                let _permit = match &self.service_download_gate {
                    Some(gate) => Some(
                        gate.clone()
                            .acquire_owned()
                            .await
                            .map_err(|_| Error::Cancelled)?,
                    ),
                    None => None,
                };
                operation.await
            },
        )
        .await
        .map_err(|_| Error::Transport)?
    }
    /// Sends a GET request. A response that announces more than `limit` bytes is refused.
    pub(crate) async fn cdn_get(
        &self,
        url: &str,
        credentials: &CdnCredentials,
        limit: u64,
    ) -> Result<reqwest::Response, Error> {
        let request = self.cdn_http.get(url);
        let request = match credentials {
            Some((username, password)) => request.basic_auth(username, Some(password)),
            None => request,
        };
        let response = request.send().await.map_err(|_| Error::Transport)?;
        status(&response)?;
        if response.content_length().is_some_and(|n| n > limit) {
            return Err(Error::Size);
        }
        Ok(response)
    }
    /// Downloads into a staged file. The caller checks what arrived and then syncs the file.
    ///
    /// The entire run lives in a private directory. Retried requests truncate this unpublished
    /// file; no Range continuation or mixed-generation append.
    pub(crate) async fn cdn_save(
        &self,
        url: &str,
        credentials: &CdnCredentials,
        path: &Path,
        limit: u64,
    ) -> Result<(tokio::fs::File, Digested), Error> {
        let mut response = self.cdn_get(url, credentials, limit).await?;
        let mut file = staged::create_file(path)?;
        let mut meter = Meter::new(limit);
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Transport)? {
            meter.update(&chunk)?;
            file.write_all(&chunk).await.map_err(|_| Error::Io)?;
        }
        Ok((file, meter.finish()))
    }
}
