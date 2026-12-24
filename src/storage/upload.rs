//! Writes objects with retries and verifies each one by reading it back.
use super::{
    backend::storage_error, destination::Destination, progress::Reporter,
    remote_check::check_remote, runtime::Publisher,
};
use crate::Error;
use futures_util::{FutureExt, Stream, StreamExt};
use opendal::Operator;
use sha2::{Digest, Sha256};
use sirius_asset_core::cancel::cancelled;
use sirius_asset_journal::verify::Object;
use sirius_asset_layout::content_type;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    sync::{watch, OwnedSemaphorePermit},
};

/// Multipart part size for streamed writes.
pub(super) const WRITE_CHUNK: usize = 8 * 1024 * 1024;

impl Publisher<'_> {
    /// Deadline of one object attempt (write plus read-back): `object_timeout_seconds` for every
    /// started 64 MiB, so a large object gets time in proportion to its size.
    pub(super) fn attempt_deadline(&self, bytes: u64) -> tokio::time::Instant {
        let units = 1 + bytes / (64 * 1024 * 1024);
        tokio::time::Instant::now()
            + Duration::from_secs(self.config.object_timeout_seconds.saturating_mul(units))
    }

    /// Write an in-memory object (markers and `_sirius` files), verify it by read-back and
    /// retry transient failures.
    pub(super) async fn write_small(
        &self,
        op: &Operator,
        key: &str,
        bytes: Vec<u8>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let expected = hex::encode(Sha256::digest(&bytes));
        for attempt in 0..self.config.attempts {
            let task = async {
                let _permit = self.acquire_upload().await?;
                if bytes.len() > WRITE_CHUNK {
                    // Stable manifests reach hundreds of MB: stream them as multipart parts
                    // instead of one request body.
                    let mut writer = op
                        .writer_with(key)
                        .content_type(content_type(key))
                        .chunk(WRITE_CHUNK)
                        .concurrent(1)
                        .await
                        .map_err(storage_error)?;
                    let written = async {
                        for part in bytes.chunks(WRITE_CHUNK) {
                            writer.write(part.to_vec()).await.map_err(storage_error)?;
                        }
                        writer.close().await.map_err(storage_error)
                    }
                    .await;
                    if let Err(error) = written {
                        let _ = tokio::time::timeout(Duration::from_secs(3), writer.abort()).await;
                        return Err(error);
                    }
                } else {
                    op.write_with(key, bytes.clone())
                        .content_type(content_type(key))
                        .await
                        .map_err(storage_error)?;
                }
                check_remote(op, key, bytes.len() as u64, &expected).await
            };
            match controlled(task, stop, self.attempt_deadline(bytes.len() as u64)).await {
                Err(Error::Transport) if attempt + 1 < self.config.attempts => {
                    self.back_off(attempt, stop).await?;
                }
                result => return result,
            }
        }
        Err(Error::Storage)
    }

    /// Write an in-memory object at `path` below the prefix of `destination`.
    pub(super) async fn write_at(
        &self,
        destination: &Destination,
        path: &str,
        bytes: Vec<u8>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        self.write_small(
            destination.writer(path),
            &destination.key(path),
            bytes,
            stop,
        )
        .await
    }

    /// Upload files of the export, each to its path below the prefix of `destination`, and return
    /// their number and total size. The first failure prevents uploads that have not started.
    pub(super) async fn upload_all(
        &self,
        destination: &Destination,
        input: &Path,
        objects: impl Stream<Item = Result<(String, Object), Error>> + Send,
        stop: &watch::Receiver<bool>,
        progress: &mut Reporter,
    ) -> Result<(usize, u64), Error> {
        let failed = Arc::new(AtomicBool::new(false));
        let work = objects
            .map(|object| {
                let failed = failed.clone();
                let stop = stop.clone();
                async move {
                    if failed.load(Ordering::Acquire) {
                        return Err(Error::Cancelled);
                    }
                    let result = async {
                        let (path, object) = object?;
                        let key = destination.key(&path);
                        self.upload(destination.writer(&path), &key, input, &object, stop)
                            .await?;
                        Ok(object.bytes)
                    }
                    .await;
                    if result.is_err() {
                        failed.store(true, Ordering::Release);
                    }
                    result
                }
                .boxed()
            })
            .buffer_unordered(self.config.concurrency);
        tokio::pin!(work);
        let mut error = None;
        let mut bytes = 0_u64;
        let mut files = 0_usize;
        // Drain in-flight uploads, including their multipart aborts, before returning.
        while let Some(result) = work.next().await {
            match result {
                Ok(size) => {
                    files += 1;
                    bytes = bytes.checked_add(size).ok_or(Error::Size)?;
                    progress.advance(1, size)?;
                }
                Err(e) => {
                    if error.is_none() {
                        error = Some(e);
                    }
                }
            }
        }
        match error {
            Some(error) => Err(error),
            None => Ok((files, bytes)),
        }
    }

    async fn upload(
        &self,
        op: &Operator,
        key: &str,
        input: &Path,
        object: &Object,
        mut stop: watch::Receiver<bool>,
    ) -> Result<(), Error> {
        for attempt in 0..self.config.attempts {
            match self.upload_once(op, key, input, object, &mut stop).await {
                Err(Error::Transport) if attempt + 1 < self.config.attempts => {
                    self.back_off(attempt, &mut stop).await?;
                }
                result => return result,
            }
        }
        Err(Error::Storage)
    }
    /// Wait before the attempt that follows `attempt`.
    async fn back_off(
        &self,
        attempt: usize,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let delay = (self.config.retry_delay_ms * (1 << attempt)).min(30_000);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(delay)) => Ok(()),
            _ = cancelled(stop) => Err(Error::Cancelled),
        }
    }
    async fn acquire_upload(&self) -> Result<Option<OwnedSemaphorePermit>, Error> {
        match &self.runtime.upload_gate {
            Some(gate) => gate
                .clone()
                .acquire_owned()
                .await
                .map(Some)
                .map_err(|_| Error::Cancelled),
            None => Ok(None),
        }
    }
    async fn upload_once(
        &self,
        op: &Operator,
        key: &str,
        input: &Path,
        object: &Object,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let deadline = self.attempt_deadline(object.bytes);
        let _permit = controlled(self.acquire_upload(), stop, deadline).await?;
        let source = input.join(&object.path);
        let meta = controlled(
            async {
                tokio::fs::symlink_metadata(&source)
                    .await
                    .map_err(|_| Error::Io)
            },
            stop,
            deadline,
        )
        .await?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() != object.bytes {
            return Err(Error::Verification);
        }
        let mut writer = controlled(
            async {
                op.writer_with(key)
                    .content_type(content_type(key))
                    .chunk(WRITE_CHUNK)
                    .concurrent(1)
                    .await
                    .map_err(storage_error)
            },
            stop,
            deadline,
        )
        .await?;
        let operation = async {
            let mut file = tokio::fs::File::open(source).await.map_err(|_| Error::Io)?;
            let mut buffer = vec![0; 64 * 1024];
            let mut hasher = Sha256::new();
            let mut size = 0_u64;
            loop {
                let n = file.read(&mut buffer).await.map_err(|_| Error::Io)?;
                if n == 0 {
                    break;
                }
                size = size.checked_add(n as u64).ok_or(Error::Verification)?;
                if size > object.bytes {
                    return Err(Error::Verification);
                }
                hasher.update(&buffer[..n]);
                writer
                    .write(buffer[..n].to_vec())
                    .await
                    .map_err(storage_error)?;
            }
            if size != object.bytes || hex::encode(hasher.finalize()) != object.sha256 {
                return Err(Error::Verification);
            }
            writer.close().await.map_err(storage_error)?;
            check_remote(op, key, object.bytes, &object.sha256).await
        };
        let result = controlled(operation, stop, deadline).await;
        if result.is_err() {
            // Best effort, bounded abort; interrupted remote uploads may need bucket lifecycle cleanup.
            let _ = tokio::time::timeout(Duration::from_secs(3), writer.abort()).await;
        }
        result
    }
}
/// Run `task` until `deadline` or cancellation.
pub(super) async fn controlled<T>(
    task: impl std::future::Future<Output = Result<T, Error>>,
    stop: &mut watch::Receiver<bool>,
    deadline: tokio::time::Instant,
) -> Result<T, Error> {
    if *stop.borrow() {
        return Err(Error::Cancelled);
    }
    tokio::select! {
        result = tokio::time::timeout_at(deadline, task) => result.map_err(|_| Error::Transport)?,
        _ = cancelled(stop) => Err(Error::Cancelled),
    }
}
