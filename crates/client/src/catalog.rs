//! The catalog file and, for Global, the hash that pins its generation.
use crate::{cdn::CdnCredentials, response::bounded_body, retry::Failed, CatalogClient};
use sirius_asset_core::{log, Error};
use sirius_asset_files::digest::Digested;
use std::path::Path;

impl CatalogClient {
    pub(crate) async fn download_catalog(
        &self,
        url: &str,
        credentials: &CdnCredentials,
        path: &Path,
    ) -> Result<Digested, Error> {
        let policy = &self.config.network.catalog_retry;
        let request = || self.download_catalog_once(url, credentials, path);
        policy
            .run(request, |Failed { attempt, error, .. }| {
                tracing::warn!(
                    target: log::ROOT,
                    stage = "catalog_attempt_failed",
                    attempt,
                    error_code = error.code(),
                    status = error.http_status(),
                    "Catalog request failed"
                )
            })
            .await
    }
    pub(crate) async fn download_catalog_once(
        &self,
        url: &str,
        credentials: &CdnCredentials,
        path: &Path,
    ) -> Result<Digested, Error> {
        const MAX: u64 = 64 * 1024 * 1024;
        self.cdn_attempt(async {
            let (file, catalog) = self.cdn_save(url, credentials, path, MAX).await?;
            if catalog.prefix != [0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0] || catalog.bytes <= 8 {
                return Err(Error::Catalog);
            }
            file.sync_all().await.map_err(|_| Error::Io)?;
            Ok(catalog)
        })
        .await
    }
    /// Global catalog `.hash` (the client's catalog version token): bounded, retried like the
    /// catalog, 32 hex digits after trimming.
    pub(crate) async fn catalog_hash(
        &self,
        url: &str,
        credentials: &CdnCredentials,
    ) -> Result<String, Error> {
        const MAX: usize = 256;
        let policy = &self.config.network.catalog_retry;
        let request = || {
            self.cdn_attempt(async {
                let response = self.cdn_get(url, credentials, MAX as u64).await?;
                let bytes = bounded_body(response, MAX).await?;
                parse_hash(&bytes).ok_or(Error::Catalog)
            })
        };
        policy
            .run(request, |Failed { attempt, error, .. }| {
                tracing::warn!(
                    target: log::ROOT,
                    stage = "catalog_hash_attempt_failed",
                    attempt,
                    error_code = error.code(),
                    status = error.http_status(),
                    "Catalog hash request failed"
                )
            })
            .await
    }
}
fn parse_hash(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?.trim();
    (text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}
