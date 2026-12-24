//! Reads stored objects back, for example to compare them with the bytes that were sent.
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
    if remote_size(op, key).await?.ok_or(Error::Storage)? != bytes {
        return Err(Error::Verification);
    }
    if remote_digest(op, key, bytes).await? != hash {
        return Err(Error::Verification);
    }
    Ok(())
}

/// The size of an object, or `None` when there is none. A local store can have a directory there, whose
/// length of zero must not pass for an empty object.
pub(super) async fn remote_size(op: &Operator, key: &str) -> Result<Option<u64>, Error> {
    match op.stat(key).await {
        Ok(meta) if meta.is_file() => Ok(Some(meta.content_length())),
        Ok(_) => Err(Error::Storage),
        Err(error) if error.kind() == opendal::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage_error(error)),
    }
}

/// The digest of an object of `bytes` bytes. Another length is an error.
pub(super) async fn remote_digest(op: &Operator, key: &str, bytes: u64) -> Result<String, Error> {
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
    if stored.bytes != bytes {
        return Err(Error::Verification);
    }
    Ok(stored.sha256)
}
