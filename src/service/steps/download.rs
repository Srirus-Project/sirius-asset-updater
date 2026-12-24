//! Fetches the current catalog and its files into the job's directory.
use super::{documents, Run};
use crate::{Error, IDENTITY};
use sirius_asset_client::{self as client, CatalogClient};
use sirius_asset_core::cancel::cancelled;
use sirius_asset_jobs::Progress;
use std::{path::PathBuf, time::Duration};
use tokio::sync::watch;

impl Run<'_> {
    pub(super) async fn download(&self) -> Result<PathBuf, Error> {
        self.progress.phase("download").await?;
        let path = self.profile.download_config.as_ref().ok_or(Error::Config)?;
        let mut config = documents::download(self.profile, path)?;
        config.output = self.root.join("downloads");
        let mut client = CatalogClient::new(config, IDENTITY)?;
        client.set_service_download_gate(self.gates.downloads.clone());
        let (progress_tx, progress_rx) = watch::channel(client::Progress::default());
        client.set_download_progress(progress_tx);
        let mut stop = self.stop.clone();
        let work = client.fetch();
        tokio::pin!(work);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = cancelled(&mut stop) => return Err(Error::Cancelled),
                _ = tick.tick() => {
                    let current = *progress_rx.borrow();
                    self.progress.record(download_progress(current)).await?;
                }
            }
        }
    }
}
/// A file that cannot be downloaded ends the run, so none is ever counted as failed.
fn download_progress(current: client::Progress) -> Progress {
    Progress {
        phase: "download".into(),
        completed: current.completed,
        failed: 0,
        total: current.total,
        bytes: current.bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_shows_the_counters_of_the_client_under_the_download_phase() {
        for (completed, total, bytes) in [(0, None, 0), (1, Some(2), 5)] {
            let progress = download_progress(client::Progress {
                completed,
                total,
                bytes,
            });
            assert_eq!(progress.phase, "download");
            assert_eq!(progress.failed, 0);
            assert_eq!(
                (progress.completed, progress.total, progress.bytes),
                (completed, total, bytes)
            );
        }
    }
}
