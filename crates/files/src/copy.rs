//! Bounded copies that hash what they copy. The caller opens both sides, and syncs the target once it has
//! accepted the digest.
use crate::{
    digest::{Digested, Meter},
    FileError,
};
use sirius_asset_core::cancel;
use std::{
    io::{Read, Write},
    sync::atomic::AtomicBool,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const CHUNK: usize = 64 * 1024;

/// Copies a source that must have exactly `bytes` bytes. Nothing over that size is written. Dropping the
/// future stops the work.
pub async fn exact(
    source: &mut (impl AsyncRead + Unpin),
    target: &mut (impl AsyncWrite + Unpin),
    bytes: u64,
) -> Result<Digested, FileError> {
    complete(up_to(source, target, bytes).await?, bytes)
}

/// [`exact`] for blocking code. It ends soon after `cancel` is raised.
pub fn exact_blocking(
    source: &mut impl Read,
    target: &mut impl Write,
    bytes: u64,
    cancel: &AtomicBool,
) -> Result<Digested, FileError> {
    complete(up_to_blocking(source, target, bytes, cancel)?, bytes)
}

fn complete(digested: Digested, bytes: u64) -> Result<Digested, FileError> {
    if digested.bytes == bytes {
        Ok(digested)
    } else {
        Err(FileError::Changed)
    }
}

pub(crate) async fn up_to(
    source: &mut (impl AsyncRead + Unpin),
    target: &mut (impl AsyncWrite + Unpin),
    limit: u64,
) -> Result<Digested, FileError> {
    let mut meter = Meter::new(limit);
    let mut buffer = vec![0; CHUNK];
    loop {
        let count = source.read(&mut buffer).await?;
        if count == 0 {
            return Ok(meter.finish());
        }
        meter.update(&buffer[..count])?;
        target.write_all(&buffer[..count]).await?;
    }
}

pub(crate) fn up_to_blocking(
    source: &mut impl Read,
    target: &mut impl Write,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<Digested, FileError> {
    let mut meter = Meter::new(limit);
    let mut buffer = vec![0; CHUNK];
    loop {
        cancel::check(cancel).map_err(|_| FileError::Cancelled)?;
        let count = source.read(&mut buffer)?;
        if count == 0 {
            return Ok(meter.finish());
        }
        meter.update(&buffer[..count])?;
        target.write_all(&buffer[..count])?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest::sha256;
    use std::{future::Future, sync::atomic::Ordering};

    /// Runs both variants, which have to agree, and returns the result with what was written.
    async fn both(source: &[u8], bytes: u64) -> (Result<Digested, FileError>, Vec<u8>) {
        let (mut written, mut blocking_written) = (Vec::new(), Vec::new());
        let result = exact(&mut &*source, &mut written, bytes).await;
        let flag = AtomicBool::new(false);
        let blocking = exact_blocking(&mut &*source, &mut blocking_written, bytes, &flag);
        match (&result, &blocking) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
            _ => panic!("{result:?} and {blocking:?}"),
        }
        assert_eq!(written, blocking_written);
        (result, written)
    }

    #[tokio::test]
    async fn copies_are_complete_and_hashed() {
        for size in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK] {
            let source: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let (result, written) = both(&source, size as u64).await;
            let digested = result.unwrap();
            assert_eq!(digested.bytes, size as u64);
            assert_eq!(digested.sha256, sha256(&source));
            assert_eq!(digested.prefix, source[..size.min(8)]);
            assert_eq!(written, source);
        }
    }

    #[tokio::test]
    async fn a_source_that_grew_or_shrank_is_refused() {
        // The metadata said three bytes, reading tells something else.
        let (result, written) = both(b"abcd", 3).await;
        assert!(matches!(result, Err(FileError::TooLong)));
        assert!(written.is_empty());
        let (result, _) = both(b"ab", 3).await;
        assert!(matches!(result, Err(FileError::Changed)));
        let long = vec![1; 2 * CHUNK];
        let (result, written) = both(&long, CHUNK as u64).await;
        assert!(matches!(result, Err(FileError::TooLong)));
        assert_eq!(written.len(), CHUNK, "nothing over the limit is written");
    }

    #[test]
    fn blocking_copy_stops_between_chunks_when_cancelled() {
        struct CancelAfterFirst<'a>(&'a AtomicBool, usize);
        impl Write for CancelAfterFirst<'_> {
            fn write(&mut self, chunk: &[u8]) -> std::io::Result<usize> {
                self.0.store(true, Ordering::Relaxed);
                self.1 += chunk.len();
                Ok(chunk.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let flag = AtomicBool::new(false);
        let mut target = CancelAfterFirst(&flag, 0);
        let source = vec![1; 3 * CHUNK];
        let result = exact_blocking(&mut &*source, &mut target, source.len() as u64, &flag);
        assert!(matches!(result, Err(FileError::Cancelled)));
        assert_eq!(target.1, CHUNK);
    }

    #[tokio::test]
    async fn dropping_the_copy_stops_it() {
        let (mut sender, mut source) = tokio::io::duplex(16);
        let mut target = Vec::new();
        sender.write_all(b"abc").await.unwrap();
        {
            let mut work = std::pin::pin!(exact(&mut source, &mut target, 6));
            // One poll copies what is there and then waits for the rest.
            let poll = std::future::poll_fn(|context| {
                std::task::Poll::Ready(work.as_mut().poll(context).is_pending())
            });
            assert!(poll.await);
        }
        sender.write_all(b"def").await.unwrap();
        assert_eq!(target, b"abc");
        let mut rest = [0; 3];
        source.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"def");
    }
}
