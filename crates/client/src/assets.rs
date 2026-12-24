//! The resources of a catalog: batches within the byte budget, the download cache, retries and decryption.
use crate::{
    cache::{self, Cache},
    cdn::CdnCredentials,
    config::AssetConfig,
    crypt::BundleKey,
    CatalogClient,
};
use sirius_asset_catalog::{
    Asset, AssetReceipt, Catalog, CatalogTarget, Plan, SnapshotResponse, UpdateReceipt,
};
use sirius_asset_core::{log, provider::Provider, secret, Error};
use sirius_asset_files::{
    digest::{self, Digested, Expect},
    staged,
};
use std::{path::Path, time::Duration};

/// What every resource of one run has in common.
struct Run<'a> {
    config: &'a AssetConfig,
    credentials: &'a CdnCredentials,
    stage: &'a Path,
    /// The bundle directory comes from the layout, not the URL text.
    remote_dir: &'a str,
    cache: Option<&'a Cache>,
    cache_scope: cache::Scope,
    key: Option<BundleKey>,
}
impl Run<'_> {
    /// The resource from its cache entry. An entry that is not what the resource must be, or that the
    /// key does not decrypt, counts as none, and the download replaces it: a name in the cache does not
    /// say which key the file was encrypted with.
    async fn reuse(
        &self,
        cache: &Cache,
        entry: &str,
        asset: &Asset,
        path: &Path,
        limit: u64,
    ) -> Result<Option<AssetReceipt>, Error> {
        let Some(cached) = cache::restore(cache.root(), entry, path, limit).await? else {
            return Ok(None);
        };
        let receipt = match check(asset, &cached) {
            Ok(()) => self.finish(asset, path, cached).await,
            Err(error) => Err(error),
        };
        match receipt {
            Err(error @ (Error::Bundle | Error::Transport)) => {
                tracing::warn!(
                    target: log::UPDATE,
                    stage = "cache_entry_refused",
                    error_code = error.code(),
                    "Cached file is not usable and will be downloaded again"
                );
                Ok(None)
            }
            receipt => {
                let receipt = receipt?;
                cache.mark_used(entry)?;
                tracing::debug!(
                    target: log::UPDATE,
                    stage = "cache_hit",
                    "Verified download cache hit"
                );
                Ok(Some(receipt))
            }
        }
    }
    /// Decrypts a file that passed [`check`] in its place and describes the result.
    async fn finish(
        &self,
        asset: &Asset,
        path: &Path,
        downloaded: Digested,
    ) -> Result<AssetReceipt, Error> {
        let mut decrypted = false;
        if let Some(key) = self
            .key
            .as_ref()
            .filter(|_| asset.provider == Provider::EncryptedBundle)
        {
            let basename = asset
                .relative_path
                .rsplit('/')
                .next()
                .ok_or(Error::AssetPath)?;
            decrypted = key.decrypt_file(path, basename).await?;
        }
        let stored_sha256 = if decrypted {
            digest::file(path, Expect::Any).await?.sha256
        } else {
            downloaded.sha256.clone()
        };
        Ok(AssetReceipt {
            relative_path: asset.relative_path.clone(),
            provider: asset.provider,
            bytes: downloaded.bytes,
            downloaded_sha256: downloaded.sha256,
            stored_sha256,
            decrypted,
        })
    }
}
/// Whether these bytes can be the resource. Another length than the catalog names is an incomplete or
/// foreign answer of the CDN, which the next attempt may correct.
fn check(asset: &Asset, file: &Digested) -> Result<(), Error> {
    if let Some(content) = asset.content.filter(|content| content.bytes != file.bytes) {
        tracing::warn!(
            target: log::UPDATE,
            stage = "asset_length",
            bytes = file.bytes,
            expected_bytes = content.bytes,
            "Asset does not have the length that the catalog names"
        );
        return Err(Error::Transport);
    }
    if file.bytes == 0 || (asset.provider == Provider::UnityBundle && file.prefix != b"UnityFS\0") {
        return Err(Error::Bundle);
    }
    Ok(())
}
impl CatalogClient {
    pub(crate) async fn download_assets(
        &self,
        snapshot: &SnapshotResponse,
        target: &CatalogTarget,
        credentials: &CdnCredentials,
        stage: &Path,
        config: &AssetConfig,
        mut cache: Option<&mut Cache>,
    ) -> Result<UpdateReceipt, Error> {
        let catalog_bytes = tokio::fs::read(stage.join("catalog_main.bin"))
            .await
            .map_err(|_| Error::Io)?;
        let catalog = Catalog::parse(&catalog_bytes)?;
        // Re-validate freshness.
        if snapshot.target(&self.config.expected(), chrono::Utc::now())? != *target {
            return Err(Error::Snapshot);
        }
        let mut plan = catalog.select(&config.selection)?.plan_with(
            &target.bundle_base_url,
            target.remote_placeholder.as_deref(),
        )?;
        config.selection.prioritize(&mut plan)?;
        self.report_download(0, Some(plan.assets.len()), 0);
        let cache_scope = cache::Scope {
            region: self.config.region.name(),
            environment: self.config.environment.clone(),
            platform: self.config.platform().name(),
            cdn_root: snapshot.snapshot.effective_cdn_root.clone(),
            catalog_url: target.catalog_url.clone(),
            catalog_sha256: digest::sha256(&catalog_bytes),
        };
        if let Some(cache) = &mut cache {
            cache.protect(plan.assets.iter().map(|asset| cache_scope.entry(asset)));
        }
        let run = Run {
            config,
            credentials,
            stage,
            remote_dir: &target.bundle_base_url,
            cache: cache.as_deref(),
            cache_scope,
            key: config
                .decrypt
                .as_ref()
                .map(|c| {
                    BundleKey::from_hex(
                        &secret::present(&c.key_hex_env)?,
                        &secret::present(&c.nonce_seed_hex_env)?,
                    )
                })
                .transpose()?,
        };
        let receipt = self.download_plan(snapshot, &run, &plan).await?;
        // Preserve the provider/dependency graph, not just a list of bundle names.
        let graph = sonic_rs::to_vec(&catalog).map_err(|_| Error::Catalog)?;
        staged::write(&stage.join("locations.json"), &graph).await?;
        tracing::info!(
            target: log::UPDATE,
            stage = "version_recheck",
            "Rechecking download version"
        );
        self.revalidate(snapshot).await?;
        Ok(receipt)
    }
    /// Downloads in batches. The snapshot is checked again whenever a batch starts late enough.
    async fn download_plan(
        &self,
        snapshot: &SnapshotResponse,
        run: &Run<'_>,
        plan: &Plan,
    ) -> Result<UpdateReceipt, Error> {
        let config = run.config;
        let total = plan.assets.len();
        let mut receipt = UpdateReceipt {
            selection: config.selection.clone(),
            cache_hits: 0,
            assets: Vec::new(),
            embedded_locations: plan.embedded_locations,
            logical_locations: plan.logical_locations,
            total_bytes: 0,
        };
        let mut last_check = tokio::time::Instant::now();
        let mut next = 0;
        while next < total {
            if last_check.elapsed()
                >= Duration::from_millis(self.config.network.revalidate_interval_ms)
            {
                self.revalidate(snapshot).await?;
                last_check = tokio::time::Instant::now();
            }
            let remaining = config
                .max_total_bytes
                .checked_sub(receipt.total_bytes)
                .ok_or(Error::Size)?;
            if remaining == 0 {
                return Err(Error::Size);
            }
            // Reserve each worker's worst-case file size before dispatch. Near the
            // total budget, fall back to one worker so small files can still fit.
            let workers = config
                .concurrency
                .min((remaining / config.max_file_bytes).max(1) as usize);
            let end = (next + workers).min(total);
            let limit = remaining.min(config.max_file_bytes);
            let tasks = plan.assets[next..end]
                .iter()
                .map(|asset| self.obtain_asset(run, asset, limit));
            for (asset, cache_hit) in futures_util::future::try_join_all(tasks).await? {
                receipt.total_bytes += asset.bytes;
                receipt.cache_hits += usize::from(cache_hit);
                receipt.assets.push(asset);
            }
            next = end;
            self.report_download(next, Some(total), receipt.total_bytes);
            tracing::info!(
                target: log::UPDATE,
                stage = "asset",
                completed = next,
                total,
                bytes = receipt.total_bytes,
                "Asset download progress"
            );
        }
        Ok(receipt)
    }
    /// One resource from the cache or the CDN, decrypted when it has to be. The flag reports a cache hit.
    async fn obtain_asset(
        &self,
        run: &Run<'_>,
        asset: &Asset,
        limit: u64,
    ) -> Result<(AssetReceipt, bool), Error> {
        let path = run.stage.join("assets").join(&asset.relative_path);
        staged::create_dir(path.parent().ok_or(Error::AssetPath)?)?;
        let Some(cache) = run.cache else {
            let downloaded = self.download_asset(run, asset, &path, limit).await?;
            return Ok((run.finish(asset, &path, downloaded).await?, false));
        };
        let entry = run.cache_scope.entry(asset);
        if let Some(receipt) = run.reuse(cache, &entry, asset, &path, limit).await? {
            return Ok((receipt, true));
        }
        let downloaded = self.download_asset(run, asset, &path, limit).await?;
        let pending = cache::Pending::prepare(cache.root(), &entry, &path, &downloaded).await?;
        let receipt = run.finish(asset, &path, downloaded).await?;
        pending.commit().await?;
        Ok((receipt, false))
    }
    async fn download_asset(
        &self,
        run: &Run<'_>,
        asset: &Asset,
        path: &Path,
        limit: u64,
    ) -> Result<Digested, Error> {
        let url = format!("{}/{}", run.remote_dir, asset.relative_path);
        let policy = &self.config.network.asset_retry;
        for attempt in 0..policy.attempts {
            let result = self
                .cdn_attempt(self.download_asset_once(&url, run.credentials, path, limit, asset))
                .await;
            match result {
                Ok(downloaded) => return Ok(downloaded),
                Err(error) => {
                    tracing::warn!(
                        target: log::UPDATE,
                        stage = "asset_attempt_failed",
                        attempt = attempt + 1,
                        error_code = error.code(),
                        status = error.http_status(),
                        "Asset request failed"
                    );
                    if !policy.retry(&error, attempt) {
                        return Err(error);
                    }
                    tokio::time::sleep(policy.delay(attempt)).await;
                }
            }
        }
        Err(Error::Transport)
    }
    async fn download_asset_once(
        &self,
        url: &str,
        credentials: &CdnCredentials,
        path: &Path,
        limit: u64,
        asset: &Asset,
    ) -> Result<Digested, Error> {
        let (file, downloaded) = self.cdn_save(url, credentials, path, limit).await?;
        check(asset, &downloaded)?;
        file.sync_all().await.map_err(|_| Error::Io)?;
        Ok(downloaded)
    }
}
