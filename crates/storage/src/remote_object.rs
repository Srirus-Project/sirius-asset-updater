//! Reads one small object, for example a configuration that is kept in a store.
use super::Backend;
use sirius_asset_core::Error;
use std::time::Duration;

/// Read the object `key` of a validated backend. `limit` bounds its size in bytes and `timeout` the
/// whole operation, including the acquisition of credentials.
///
/// The size is checked before the content is requested. Then exactly the stated length is read, so an
/// object that grows meanwhile cannot exceed the limit, and one that shrinks is refused.
///
/// - [`Error::Transport`]: the time is over, or the store may answer later.
/// - [`Error::Size`]: the object is larger than `limit`.
/// - [`Error::Config`]: the object is empty, or the store cannot be opened.
/// - [`Error::Secret`]: a credential reference is no longer valid.
/// - [`Error::RemoteConfig`]: anything else, for example no such object or no permission.
pub async fn read(
    backend: &Backend,
    key: &str,
    limit: u64,
    timeout: Duration,
) -> Result<Vec<u8>, Error> {
    tokio::time::timeout(timeout, read_stated_length(backend, key, limit))
        .await
        .map_err(|_| Error::Transport)?
}

async fn read_stated_length(backend: &Backend, key: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let op = backend.reader()?;
    let meta = op.stat(key).await.map_err(read_error)?;
    if !meta.mode().is_file() {
        return Err(Error::RemoteConfig);
    }
    let length = meta.content_length();
    if length > limit {
        return Err(Error::Size);
    }
    if length == 0 {
        return Err(Error::Config);
    }
    let data = op
        .read_with(key)
        .range(0..length)
        .await
        .map_err(read_error)?;
    if data.len() as u64 != length {
        return Err(Error::RemoteConfig);
    }
    Ok(data.to_vec())
}

fn read_error(error: opendal::Error) -> Error {
    if error.is_temporary() {
        Error::Transport
    } else {
        Error::RemoteConfig
    }
}
