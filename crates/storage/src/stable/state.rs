//! The files below `_sirius`: how earlier ones are read and how lists are written, one JSON document
//! per line.
use crate::{
    backend::storage_error, destination::Destination, remote_check::remote_size,
    runtime::Publisher, upload::controlled,
};
use serde::{Deserialize, Serialize};
use sirius_asset_core::Error;
use std::time::Duration;
use tokio::sync::watch;

const MAX_BYTES: u64 = 1024 * 1024 * 1024;

impl Publisher<'_> {
    /// The state file at `path`; `None` when there is none. [`Error::Size`] means that it is larger
    /// than any publication would write.
    pub(super) async fn read_state(
        &self,
        destination: &Destination,
        path: &str,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Option<Vec<u8>>, Error> {
        let (op, key) = (destination.operator(), destination.key(path));
        let deadline = tokio::time::Instant::now()
            + Duration::from_secs(self.config.object_timeout_seconds.saturating_mul(4));
        controlled(
            async {
                match remote_size(op, &key).await? {
                    Some(bytes) if bytes > MAX_BYTES => Err(Error::Size),
                    Some(_) => Ok(Some(op.read(&key).await.map_err(storage_error)?.to_vec())),
                    None => Ok(None),
                }
            },
            stop,
            deadline,
        )
        .await
    }
}

/// Blank lines are ignored.
pub(super) fn decode_lines<'a, T: Deserialize<'a>>(
    bytes: &'a [u8],
) -> impl Iterator<Item = Result<T, sonic_rs::Error>> + use<'a, T> {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(sonic_rs::from_slice)
}

pub(super) fn encode_lines<T: Serialize>(
    documents: impl Iterator<Item = T>,
) -> Result<Vec<u8>, Error> {
    let mut lines = Vec::new();
    for document in documents {
        lines.extend(sonic_rs::to_vec(&document).map_err(|_| Error::Verification)?);
        lines.push(b'\n');
    }
    Ok(lines)
}
