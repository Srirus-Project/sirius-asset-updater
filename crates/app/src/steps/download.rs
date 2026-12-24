//! Fetches the current catalog and its files into the job's directory.
use super::Run;
use sirius_asset_client::{self as client, CatalogClient};
use sirius_asset_core::{cancel::cancelled, Error};
use sirius_asset_jobs::Progress;
use std::{future::Future, path::PathBuf, time::Duration};
use tokio::sync::watch;

impl Run<'_> {
    pub(super) async fn download(&self, mut config: client::Config) -> Result<PathBuf, Error> {
        self.progress.phase("download").await?;
        config.output = self.root.join("downloads");
        let mut client = CatalogClient::new(config, self.identity)?;
        client.set_service_download_gate(self.gates.downloads.clone());
        let (progress_tx, progress_rx) = watch::channel(client::Progress::default());
        client.set_download_progress(progress_tx);
        let result = self.follow(client.fetch(), &progress_rx).await;
        // The run may have ended before anybody looked, above all when it failed.
        let versions = progress_rx.borrow().versions.clone();
        let recorded = match versions {
            Some(versions) => self.progress.target(versions).await,
            None => Ok(()),
        };
        let directory = result?;
        recorded.map(|()| directory)
    }
    /// Waits for `work` or a cancellation. Every second the ledger gets what the client has reported.
    async fn follow(
        &self,
        work: impl Future<Output = Result<PathBuf, Error>>,
        reported: &watch::Receiver<client::Progress>,
    ) -> Result<PathBuf, Error> {
        let mut stop = self.stop.clone();
        tokio::pin!(work);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = cancelled(&mut stop) => return Err(Error::Cancelled),
                _ = tick.tick() => {
                    let current = reported.borrow().clone();
                    self.progress.record(download_progress(&current)).await?;
                    if let Some(versions) = current.versions {
                        self.progress.target(versions).await?;
                    }
                }
            }
        }
    }
}
/// A file that cannot be downloaded ends the run, unless the CDN does not have it and the profile allows that.
fn download_progress(current: &client::Progress) -> Progress {
    Progress {
        phase: "download".into(),
        completed: current.completed,
        failed: current.missing,
        total: current.total,
        bytes: current.bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_shows_the_counters_of_the_client_under_the_download_phase() {
        for (completed, missing, total, bytes) in
            [(0, 0, None, 0), (1, 0, Some(2), 5), (1, 1, Some(2), 5)]
        {
            let progress = download_progress(&client::Progress {
                versions: None,
                completed,
                missing,
                total,
                bytes,
            });
            assert_eq!(progress.phase, "download");
            assert_eq!(progress.failed, missing);
            assert_eq!(
                (progress.completed, progress.total, progress.bytes),
                (completed, total, bytes)
            );
        }
    }
}
