//! SHA-256 digests of streams and files. No other crate hashes a file on its own.
use crate::{copy, FileError};
use sha2::{Digest, Sha256};
use std::{fs::Metadata, path::Path, sync::atomic::AtomicBool, time::SystemTime};

/// Bytes kept from the start of a stream: the magic number of every format the project reads.
const PREFIX: usize = 8;

/// What was read or copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digested {
    pub bytes: u64,
    /// Lowercase hex.
    pub sha256: String,
    /// The first bytes, at most eight.
    pub prefix: Vec<u8>,
}

/// Hashes a stream chunk by chunk and refuses the chunk that goes over the limit.
pub struct Meter {
    hash: Sha256,
    bytes: u64,
    limit: u64,
    prefix: Vec<u8>,
}
impl Meter {
    pub fn new(limit: u64) -> Self {
        Self {
            hash: Sha256::new(),
            bytes: 0,
            limit,
            prefix: Vec::with_capacity(PREFIX),
        }
    }
    /// Call this before the chunk is written, so that no target grows over the limit.
    pub fn update(&mut self, chunk: &[u8]) -> Result<(), FileError> {
        self.bytes = self
            .bytes
            .checked_add(chunk.len() as u64)
            .filter(|bytes| *bytes <= self.limit)
            .ok_or(FileError::TooLong)?;
        let missing = (PREFIX - self.prefix.len()).min(chunk.len());
        self.prefix.extend_from_slice(&chunk[..missing]);
        self.hash.update(chunk);
        Ok(())
    }
    pub fn finish(self) -> Digested {
        Digested {
            bytes: self.bytes,
            sha256: hex::encode(self.hash.finalize()),
            prefix: self.prefix,
        }
    }
}

/// Digest of bytes in memory, in lowercase hex.
pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Whether `text` is a digest as [`sha256`] writes it. Uppercase digits are refused, so that equal
/// digests are equal strings.
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What a file must be for its digest to count. Everything else is [`FileError::Changed`], or
/// [`FileError::TooLong`] when it grows while it is read.
#[derive(Clone, Copy, Debug)]
pub enum Expect {
    Any,
    /// Exactly this many bytes when it is opened and while it is read.
    Size(u64),
    /// The size as above, also after reading, and no new modification time in between.
    Unchanged(u64),
}
impl Expect {
    /// Checks the opened file. The result is for [`Self::closed`].
    fn opened(self, metadata: &Metadata) -> Result<Option<SystemTime>, FileError> {
        match self {
            Self::Size(bytes) | Self::Unchanged(bytes) if metadata.len() != bytes => {
                Err(FileError::Changed)
            }
            _ => Ok(metadata.modified().ok()),
        }
    }
    fn closed(self, opened: Option<SystemTime>, metadata: &Metadata) -> Result<(), FileError> {
        match self {
            Self::Unchanged(bytes)
                if metadata.len() != bytes || metadata.modified().ok() != opened =>
            {
                Err(FileError::Changed)
            }
            _ => Ok(()),
        }
    }
}

/// Digest of a file. Dropping the future stops the work.
pub async fn file(path: &Path, expect: Expect) -> Result<Digested, FileError> {
    let mut file = tokio::fs::File::open(path).await?;
    let opened = expect.opened(&file.metadata().await?)?;
    let mut nowhere = tokio::io::sink();
    let digested = match expect {
        Expect::Any => copy::up_to(&mut file, &mut nowhere, u64::MAX).await?,
        Expect::Size(bytes) | Expect::Unchanged(bytes) => {
            copy::exact(&mut file, &mut nowhere, bytes).await?
        }
    };
    expect.closed(opened, &file.metadata().await?)?;
    Ok(digested)
}

/// [`file`](fn@file) for blocking code. It ends soon after `cancel` is raised.
pub fn file_blocking(
    path: &Path,
    expect: Expect,
    cancel: &AtomicBool,
) -> Result<Digested, FileError> {
    let mut file = std::fs::File::open(path)?;
    let opened = expect.opened(&file.metadata()?)?;
    let mut nowhere = std::io::sink();
    let digested = match expect {
        Expect::Any => copy::up_to_blocking(&mut file, &mut nowhere, u64::MAX, cancel)?,
        Expect::Size(bytes) | Expect::Unchanged(bytes) => {
            copy::exact_blocking(&mut file, &mut nowhere, bytes, cancel)?
        }
    };
    expect.closed(opened, &file.metadata()?)?;
    Ok(digested)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// `printf abc | sha256sum`
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    /// `printf '' | sha256sum`
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn meter_counts_hashes_and_keeps_the_first_eight_bytes() {
        let empty = Meter::new(0).finish();
        assert_eq!((empty.bytes, empty.sha256.as_str()), (0, EMPTY));
        assert!(empty.prefix.is_empty());
        let mut meter = Meter::new(10);
        for chunk in ["", "0123", "45", "6789"] {
            meter.update(chunk.as_bytes()).unwrap();
        }
        assert_eq!(
            meter.finish(),
            Digested {
                bytes: 10,
                sha256: sha256(b"0123456789"),
                prefix: b"01234567".to_vec(),
            }
        );
        assert_eq!(sha256(b"abc"), ABC);
    }

    #[test]
    fn digests_in_text_have_64_lowercase_hexadecimal_digits() {
        for digest in [ABC, EMPTY, &"0".repeat(64), &"9f".repeat(32)] {
            assert!(is_sha256(digest));
        }
        let long = format!("{ABC}0");
        for text in ["", &ABC[1..], &long, &ABC.to_uppercase(), &"g".repeat(64)] {
            assert!(!is_sha256(text), "{text}");
        }
        // 64 bytes, but not 64 digits.
        assert!(!is_sha256(&"é".repeat(32)));
    }

    #[test]
    fn meter_refuses_the_first_byte_over_the_limit() {
        let mut meter = Meter::new(3);
        meter.update(b"abc").unwrap();
        assert!(matches!(meter.update(b"d"), Err(FileError::TooLong)));
        let mut meter = Meter::new(3);
        assert!(matches!(meter.update(b"abcd"), Err(FileError::TooLong)));
        let mut meter = Meter::new(u64::MAX);
        meter.bytes = u64::MAX;
        assert!(matches!(meter.update(b"a"), Err(FileError::TooLong)));
    }

    /// Runs both variants, which have to agree.
    async fn both(path: &Path, expect: Expect) -> Result<Digested, FileError> {
        let blocking = file_blocking(path, expect, &AtomicBool::new(false));
        let result = file(path, expect).await;
        match (&result, &blocking) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
            _ => panic!("{result:?} and {blocking:?}"),
        }
        result
    }

    #[tokio::test]
    async fn files_are_checked_against_the_expected_size() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        std::fs::write(&path, b"abc").unwrap();
        for expect in [Expect::Any, Expect::Size(3), Expect::Unchanged(3)] {
            let digested = both(&path, expect).await.unwrap();
            assert_eq!((digested.bytes, digested.sha256.as_str()), (3, ABC));
            assert_eq!(digested.prefix, b"abc");
        }
        for bytes in [0, 2, 4] {
            for expect in [Expect::Size(bytes), Expect::Unchanged(bytes)] {
                assert!(matches!(both(&path, expect).await, Err(FileError::Changed)));
            }
        }
        // More than one chunk.
        let long = vec![7; 3 * 64 * 1024 + 1];
        std::fs::write(&path, &long).unwrap();
        let digested = both(&path, Expect::Size(long.len() as u64)).await.unwrap();
        assert_eq!(digested.sha256, sha256(&long));
        let missing = both(&directory.path().join("missing"), Expect::Any).await;
        assert!(matches!(missing, Err(FileError::Io(_))));
    }

    #[test]
    fn only_unchanged_compares_the_file_after_reading() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        std::fs::write(&path, b"abc").unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        let before = file.metadata().unwrap();
        for expect in [Expect::Any, Expect::Size(3), Expect::Unchanged(3)] {
            let opened = expect.opened(&before).unwrap();
            assert!(expect.closed(opened, &before).is_ok());
        }
        // The same size with another modification time.
        let later = before.modified().unwrap() + Duration::from_secs(2);
        file.set_modified(later).unwrap();
        let after = file.metadata().unwrap();
        for (expect, accepted) in [
            (Expect::Any, true),
            (Expect::Size(3), true),
            (Expect::Unchanged(3), false),
        ] {
            let opened = expect.opened(&before).unwrap();
            assert_eq!(expect.closed(opened, &after).is_ok(), accepted);
        }
        // Another size with the same modification time.
        file.set_len(2).unwrap();
        file.set_modified(before.modified().unwrap()).unwrap();
        let opened = Expect::Unchanged(3).opened(&before).unwrap();
        let result = Expect::Unchanged(3).closed(opened, &file.metadata().unwrap());
        assert!(matches!(result, Err(FileError::Changed)));
    }

    #[test]
    fn blocking_digest_stops_when_cancelled() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        std::fs::write(&path, b"abc").unwrap();
        let result = file_blocking(&path, Expect::Any, &AtomicBool::new(true));
        assert!(matches!(result, Err(FileError::Cancelled)));
    }
}
