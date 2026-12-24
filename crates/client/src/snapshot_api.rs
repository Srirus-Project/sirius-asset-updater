//! The Game API: refreshing the published version and reading its snapshot. Neither token reaches a CDN.
use crate::{
    response::{bounded_body, status},
    retry::Failed,
    CatalogClient,
};
use serde::Deserialize;
use sirius_asset_catalog::SnapshotResponse;
use sirius_asset_core::{log, secret, Error};
use std::time::Duration;

impl CatalogClient {
    async fn refresh_version(&self) -> Result<(), Error> {
        let Some(name) = &self.config.refresh_token_env else {
            return Ok(());
        };
        let url = self.config.api_url(false, "system");
        let response = self
            .http
            .get(url)
            .bearer_auth(secret::present(name)?)
            .timeout(Duration::from_millis(
                self.config.network.refresh_timeout_ms,
            ))
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let bytes = bounded_api_response(response).await?;
        #[derive(Deserialize)]
        struct System {
            status: String,
        }
        let system: System = sonic_rs::from_slice(&bytes).map_err(|_| Error::Snapshot)?;
        if system.status != "available" {
            return Err(Error::Unavailable);
        }
        Ok(())
    }
    async fn read_snapshot(&self) -> Result<SnapshotResponse, Error> {
        let token = secret::present(&self.config.internal_token_env)?;
        let url = self.config.api_url(true, "resources/snapshot");
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .timeout(Duration::from_millis(
                self.config.network.snapshot_timeout_ms,
            ))
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let bytes = bounded_api_response(response).await?;
        sonic_rs::from_slice(&bytes).map_err(|_| Error::Snapshot)
    }
    /// Refresh and read are separate scoped requests: neither token reaches a CDN.
    pub(crate) async fn observed_snapshot(&self) -> Result<SnapshotResponse, Error> {
        let policy = &self.config.network.snapshot_retry;
        let request = || async {
            self.refresh_version().await?;
            let snapshot = self.read_snapshot().await?;
            snapshot.target(&self.config.expected(), chrono::Utc::now())?;
            Ok(snapshot)
        };
        let failed = |failed: Failed<'_>| {
            if !failed.last {
                tracing::warn!(
                    target: log::READINESS,
                    stage = "snapshot_retry",
                    attempt = failed.attempt,
                    error_code = failed.error.code(),
                    status = failed.error.http_status(),
                    "Snapshot request will retry"
                );
            }
        };
        policy.run(request, failed).await
    }
    pub(crate) async fn revalidate(&self, pinned: &SnapshotResponse) -> Result<(), Error> {
        let current = self.observed_snapshot().await?;
        let old = &pinned.snapshot;
        let new = &current.snapshot;
        if old.region != new.region
            || old.environment != new.environment
            || old.client_version != new.client_version
            || old.resource_version != new.resource_version
            || old.platform_hash != new.platform_hash
            || old.platform != new.platform
            || old.protocol_version != new.protocol_version
            || old.effective_cdn_root != new.effective_cdn_root
            || old.credential_ref != new.credential_ref
            || old.schema_version != new.schema_version
            || old.catalog_layout != new.catalog_layout
            || old.catalog_url != new.catalog_url
            || old.bundle_base_url != new.bundle_base_url
            || old.cdn_authorization != new.cdn_authorization
        {
            return Err(Error::Snapshot);
        }
        Ok(())
    }
    /// Queries only the configured Game API; does not request a catalog or assets.
    pub async fn probe(&self) -> Result<SnapshotResponse, Error> {
        if !self.config.check_secrets().ready {
            return Err(Error::Preflight);
        }
        self.observed_snapshot().await
    }
}
async fn bounded_api_response(response: reqwest::Response) -> Result<Vec<u8>, Error> {
    status(&response)?;
    bounded_body(response, 65536).await
}
