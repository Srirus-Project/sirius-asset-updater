//! The versioned layout: an immutable tree per publication, closed by a completion marker.
use super::{destination::Destination, inventory, progress::Reporter, runtime::Publisher};
use futures_util::StreamExt;
use sirius_asset_core::Error;
use std::path::Path;
use tokio::sync::watch;

/// Consumers must ignore prefixes without this last, verified completion marker.
const MARKER: &str = "complete.json";

impl Publisher<'_> {
    /// Upload every file of the verified `inventory`; returns their number and total size.
    pub(super) async fn publish_versioned(
        &self,
        destination: &Destination,
        input: &Path,
        inventory: &Path,
        stop: &watch::Receiver<bool>,
        progress: &mut Reporter,
    ) -> Result<(usize, u64), Error> {
        let objects = inventory::objects(inventory)
            .await?
            .map(|object| object.map(|object| (object.path.clone(), object)));
        self.upload_all(destination, input, objects, stop, progress)
            .await
    }
    pub(super) async fn write_completion_marker(
        &self,
        destination: &Destination,
        marker: Vec<u8>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        self.write_at(destination, MARKER, marker, stop).await
    }
}
