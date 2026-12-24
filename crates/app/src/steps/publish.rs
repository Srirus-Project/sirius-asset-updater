//! Publishes a verified export to every configured provider.
use super::Run;
use sirius_asset_catalog::verify::Verification;
use sirius_asset_core::Error;
use sirius_asset_jobs::Progress;
use sirius_asset_storage::{Config, Publication, PublishRuntime, ReleaseInfo, UploadProgress};
use std::{path::Path, time::Duration};
use tokio::sync::watch;

impl Run<'_> {
    pub(super) async fn publish(
        &self,
        storage: Config,
        output: &Path,
        verified: &Verification,
    ) -> Result<Publication, Error> {
        self.progress.phase("publish").await?;
        let runtime = PublishRuntime {
            upload_gate: Some(self.gates.uploads.clone()),
            release: Some(ReleaseInfo {
                resource_version: verified.resource_version.clone(),
                platform_hash: verified.platform_hash.clone(),
                catalog_sha256: verified.catalog_sha256.clone(),
            }),
        };
        let (progress_tx, progress_rx) = watch::channel(UploadProgress::default());
        let task = storage.publish_with(
            output,
            self.profile.region,
            &runtime,
            self.stop.clone(),
            Some(progress_tx),
        );
        tokio::pin!(task);
        let publication = loop {
            tokio::select! {
                result = &mut task => break result?,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    let current = progress_rx.borrow().clone();
                    if !current.phase.is_empty() {
                        let progress = Progress {
                            phase: current.phase,
                            completed: current.completed,
                            failed: 0,
                            total: Some(current.total),
                            bytes: current.bytes,
                        };
                        if self.progress.record(progress).await.is_err() {
                            let _ = self.cancel.send(true);
                            let _ = task.await;
                            return Err(Error::Io);
                        }
                    }
                }
            }
        };
        self.write_report("publication.json", &publication).await?;
        Ok(publication)
    }
}
/// Every provider counts, because each received all files.
pub(super) fn progress(publication: &Publication) -> Result<Progress, Error> {
    let providers = publication.providers.len() as u64;
    let files = (publication.files as u64)
        .checked_mul(providers)
        .ok_or(Error::Size)?;
    Ok(Progress {
        phase: "publish".into(),
        completed: files,
        failed: 0,
        total: Some(files),
        bytes: publication
            .bytes
            .checked_mul(providers)
            .ok_or(Error::Size)?,
    })
}
