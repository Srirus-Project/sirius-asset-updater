//! Compares a stored object with the bytes that were sent.
use super::backend::storage_error;
use futures_util::StreamExt;
use opendal::Operator;
use sirius_asset_core::Error;
use sirius_asset_files::digest::Meter;

pub(super) async fn check_remote(
    op: &Operator,
    key: &str,
    bytes: u64,
    hash: &str,
) -> Result<(), Error> {
    if op.stat(key).await.map_err(storage_error)?.content_length() != bytes {
        return Err(Error::Verification);
    }
    let reader = op
        .reader_with(key)
        .chunk(1024 * 1024)
        .concurrent(1)
        .await
        .map_err(storage_error)?;
    let mut stream = reader
        .into_bytes_stream(0..bytes)
        .await
        .map_err(storage_error)?;
    let mut meter = Meter::new(bytes);
    while let Some(part) = stream.next().await {
        let part = part.map_err(|error| {
            if error
                .get_ref()
                .and_then(|e| e.downcast_ref::<opendal::Error>())
                .is_some_and(|e| e.is_temporary())
            {
                Error::Transport
            } else {
                Error::Storage
            }
        })?;
        meter.update(&part).map_err(|_| Error::Verification)?;
    }
    let stored = meter.finish();
    if stored.bytes != bytes || stored.sha256 != hash {
        return Err(Error::Verification);
    }
    Ok(())
}
