//! Private staging directories: files are written there and become visible with one rename of the directory.
//!
//! Entries are created synchronously. A detached `tokio::fs` job keeps running after the future that
//! started it is dropped, and could recreate the staging tree after the `TempDir` guard removed it.
use sirius_asset_core::Error;
use std::path::Path;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;

/// A new directory below `parent`, removed again unless it is renamed. Six random characters follow the
/// prefix.
pub fn directory(parent: &Path, prefix: &str) -> Result<TempDir, Error> {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(parent)
        .map_err(|_| Error::Io)
}

pub fn create_dir(path: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(path).map_err(|_| Error::Io)
}

/// Opens an empty file. A file of an earlier attempt is truncated.
pub fn create_file(path: &Path) -> Result<tokio::fs::File, Error> {
    std::fs::File::create(path)
        .map(tokio::fs::File::from_std)
        .map_err(|_| Error::Io)
}

/// Writes a whole file and syncs it.
pub async fn write(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut file = create_file(path)?;
    file.write_all(bytes).await.map_err(|_| Error::Io)?;
    file.sync_all().await.map_err(|_| Error::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_dropped_directory_disappears_and_a_renamed_one_stays() {
        let parent = tempfile::tempdir().unwrap();
        let staging = directory(parent.path(), ".stage-").unwrap();
        let name = staging.path().file_name().unwrap().to_str().unwrap();
        let suffix = name.strip_prefix(".stage-").unwrap();
        // Cleaning up after a crash relies on this form of the name.
        assert_eq!(suffix.len(), 6);
        assert!(suffix.bytes().all(|b| b.is_ascii_alphanumeric()));
        create_dir(&staging.path().join("a/b")).unwrap();
        write(&staging.path().join("a/b/file"), b"first attempt")
            .await
            .unwrap();
        write(&staging.path().join("a/b/file"), b"second")
            .await
            .unwrap();
        let published = parent.path().join("published");
        std::fs::rename(staging.path(), &published).unwrap();
        drop(staging);
        assert_eq!(
            std::fs::read(published.join("a/b/file")).unwrap(),
            b"second"
        );

        let staging = directory(parent.path(), ".stage-").unwrap();
        write(&staging.path().join("file"), b"unfinished")
            .await
            .unwrap();
        drop(staging);
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn entries_are_not_created_after_the_directory_is_gone() {
        let parent = tempfile::tempdir().unwrap();
        let staging = directory(parent.path(), ".stage-").unwrap();
        let file = staging.path().join("file");
        drop(staging);
        assert!(matches!(create_file(&file), Err(Error::Io)));
        assert!(matches!(write(&file, b"late").await, Err(Error::Io)));
        let blocked = directory(&parent.path().join("missing"), ".stage-");
        assert!(matches!(blocked, Err(Error::Io)));
    }
}
