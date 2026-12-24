//! Reads the allowlist of verified files, one JSON line per file.
use futures_util::{stream, Stream, StreamExt};
use sirius_asset_core::Error;
use sirius_asset_journal::verify::Object;
use std::{collections::HashMap, path::Path};
use tokio::io::{AsyncBufReadExt, BufReader};

pub(super) async fn objects(
    path: &Path,
) -> Result<impl Stream<Item = Result<Object, Error>> + Send, Error> {
    let inventory = tokio::fs::File::open(path).await.map_err(|_| Error::Io)?;
    let lines = BufReader::new(inventory).lines();
    Ok(stream::unfold(
        (lines, false),
        |(mut lines, done)| async move {
            if done {
                return None;
            }
            match lines.next_line().await {
                Ok(Some(line)) => Some((
                    sonic_rs::from_str::<Object>(&line).map_err(|_| Error::Verification),
                    (lines, false),
                )),
                Ok(None) => None,
                Err(_) => Some((Err(Error::Io), (lines, true))),
            }
        },
    ))
}

/// `path -> (bytes, sha256)` of the verified export inventory.
pub(super) async fn digests(path: &Path) -> Result<HashMap<String, (u64, String)>, Error> {
    let objects = objects(path).await?;
    tokio::pin!(objects);
    let mut digests = HashMap::new();
    while let Some(object) = objects.next().await {
        let object = object?;
        digests.insert(object.path, (object.bytes, object.sha256));
    }
    Ok(digests)
}
