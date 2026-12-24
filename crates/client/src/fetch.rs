//! One complete run: preflight, snapshot, catalog, resources, receipt and publication.
use crate::{
    cache::Cache,
    cdn::CdnCredentials,
    publication::{check_output, Publication},
    CatalogClient,
};
use chrono::Utc;
use sirius_asset_catalog::{
    directory, Catalog, CatalogTarget, Receipt, SnapshotResponse, VersionPolicy,
};
use sirius_asset_core::{log, Error};
use std::path::{Path, PathBuf};

impl CatalogClient {
    /// Returns the new directory with the finished download. Nothing of a run that fails or is dropped
    /// stays behind, except for complete files in the cache. A run that is dropped while it removes old
    /// files from the cache has finished: its directory stays.
    pub async fn fetch(&self) -> Result<PathBuf, Error> {
        self.report_start();
        if !self.config.check_secrets().ready {
            return Err(Error::Preflight);
        }
        self.log_stage("output_preflight");
        check_output(&self.config.output).await?;
        let mut cache = match &self.config.assets {
            Some(assets) => Cache::open(assets)?,
            None => None,
        };
        self.log_stage("snapshot");
        let snapshot = self.observed_snapshot().await?;
        let directory = self.download(snapshot, cache.as_mut()).await?;
        if let Some(cache) = cache {
            cache.trim().await;
        }
        Ok(directory)
    }
    async fn download(
        &self,
        snapshot: SnapshotResponse,
        cache: Option<&mut Cache>,
    ) -> Result<PathBuf, Error> {
        let target = snapshot.target(&self.config.expected(), Utc::now())?;
        self.report_versions(snapshot.snapshot.versions());
        if self.config.version_policy != VersionPolicy::Exact {
            // Under the exact policy the configuration names them already.
            tracing::info!(
                target: log::ROOT,
                stage = "snapshot_versions",
                region = self.config.region.name(),
                client_version = snapshot.snapshot.client_version,
                protocol_version = snapshot.snapshot.protocol_version,
                "Versions of this download"
            );
        }
        let credentials = self.cdn_credentials(&snapshot.snapshot.effective_cdn_root)?;
        let catalog_hash = self.pin_catalog(&snapshot, &target, &credentials).await?;
        self.log_stage("catalog_download");
        let publication = Publication::stage(&self.config.output).await?;
        let catalog_path = publication.path().join(directory::CATALOG);
        let catalog = self
            .download_catalog(&target.catalog_url, &credentials, &catalog_path)
            .await?;
        let update = match &self.config.assets {
            Some(config) => Some(
                self.download_assets(
                    &snapshot,
                    &target,
                    &credentials,
                    publication.path(),
                    config,
                    cache,
                )
                .await?,
            ),
            None => {
                self.check_catalog_only(&snapshot, &catalog_path).await?;
                None
            }
        };
        if let (Some(hash_url), Some(expected)) = (&target.hash_url, &catalog_hash) {
            self.log_stage("catalog_hash_recheck");
            if self.catalog_hash(hash_url, &credentials).await? != *expected {
                return Err(Error::Snapshot);
            }
        }
        publication
            .write_receipt(&Receipt {
                snapshot: snapshot.snapshot,
                catalog_url: target.catalog_url,
                bytes: catalog.bytes,
                sha256: catalog.sha256,
                downloaded_at: Utc::now(),
                catalog_layout: Some(target.layout),
                bundle_base_url: Some(target.bundle_base_url),
                catalog_locale: self.config.catalog_locale.clone(),
                catalog_hash,
                update,
            })
            .await?;
        let name = format!(
            "catalog-{}-{}-{}",
            self.config.region.name(),
            self.config.platform().name(),
            uuid::Uuid::new_v4()
        );
        self.log_stage("publish");
        publication.publish(self.config.output.join(name)).await
    }
    /// Global: the `.hash` pins the catalog generation. The base catalog's hash must be the
    /// one the API reported; it is read again after the download and must not change.
    async fn pin_catalog(
        &self,
        snapshot: &SnapshotResponse,
        target: &CatalogTarget,
        credentials: &CdnCredentials,
    ) -> Result<Option<String>, Error> {
        let Some(hash_url) = &target.hash_url else {
            return Ok(None);
        };
        self.log_stage("catalog_hash");
        let hash = self.catalog_hash(hash_url, credentials).await?;
        if self.config.catalog_locale.is_none() && hash != snapshot.snapshot.platform_hash {
            return Err(Error::Snapshot);
        }
        Ok(Some(hash))
    }
    /// Catalog-only launch probes must validate structure, not just the magic.
    async fn check_catalog_only(
        &self,
        snapshot: &SnapshotResponse,
        catalog: &Path,
    ) -> Result<(), Error> {
        let data = tokio::fs::read(catalog).await.map_err(|_| Error::Io)?;
        Catalog::parse(&data)?;
        if self.config.refresh_token_env.is_some() {
            self.revalidate(snapshot).await
        } else {
            snapshot
                .target(&self.config.expected(), Utc::now())
                .map(drop)
        }
    }
    fn log_stage(&self, stage: &str) {
        tracing::info!(
            target: log::ROOT,
            stage,
            region = self.config.region.name(),
            "Download stage"
        );
    }
}
