//! Fetches the current catalog and its files into the job's directory.
use super::{documents, Run};
use crate::{jobs::Progress, CatalogClient, Error};
use sirius_asset_core::cancel::cancelled;
use std::{path::PathBuf, time::Duration};
use tokio::sync::watch;

impl Run<'_> {
    pub(super) async fn download(&self) -> Result<PathBuf, Error> {
        self.progress.phase("download").await?;
        let path = self.profile.download_config.as_ref().ok_or(Error::Config)?;
        let mut config = documents::download(self.profile, path)?;
        config.output = self.root.join("downloads");
        let mut client = CatalogClient::new(config)?;
        client.set_service_download_gate(self.gates.downloads.clone());
        let (progress_tx, progress_rx) = watch::channel(Progress::default());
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
                    let progress = progress_rx.borrow().clone();
                    if !progress.phase.is_empty() {
                        self.progress.record(progress).await?;
                    }
                }
            }
        }
    }
}
