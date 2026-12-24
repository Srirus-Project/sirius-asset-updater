//! The export directory on disk: regular files only, with exactly the declared names and contents.
use super::MAX_RESOURCES;
use crate::directory;
use sirius_asset_core::Error;
use sirius_asset_files::{
    digest::{self, Expect},
    FileError,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(super) async fn regular(path: &Path, directory: bool) -> Result<(), Error> {
    let meta = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| Error::Verification)?;
    if meta.file_type().is_symlink()
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(Error::Verification);
    }
    Ok(())
}
/// Digest of a regular file of `expected` bytes that nobody writes to in the meantime.
pub(super) async fn file_hash(path: &Path, expected: u64) -> Result<String, Error> {
    regular(path, false).await?;
    let digested = digest::file(path, Expect::Unchanged(expected)).await;
    digested.map(|file| file.sha256).map_err(|e| match e {
        FileError::Io(_) => Error::Io,
        _ => Error::Verification,
    })
}
/// Reject links, devices and unlisted files before reading any resource payload.
pub(super) async fn exact_tree(root: &Path, expected: &HashSet<String>) -> Result<(), Error> {
    regular(root, true).await?;
    let mut pending = vec![PathBuf::new()];
    let mut count = 0_usize;
    let mut directories = 0_usize;
    while let Some(relative) = pending.pop() {
        let mut entries = tokio::fs::read_dir(root.join(&relative))
            .await
            .map_err(|_| Error::Io)?;
        while let Some(entry) = entries.next_entry().await.map_err(|_| Error::Io)? {
            let path = relative.join(entry.file_name());
            let kind = entry.file_type().await.map_err(|_| Error::Io)?;
            if kind.is_dir() {
                directories += 1;
                // Every directory must be an ancestor of a declared file. No unrelated trees.
                let prefix = format!(
                    "{}/",
                    path.to_str().ok_or(Error::Verification)?.replace('\\', "/")
                );
                if directories > MAX_RESOURCES || !expected.iter().any(|p| p.starts_with(&prefix)) {
                    return Err(Error::Verification);
                }
                pending.push(path);
            } else if kind.is_file() {
                let normalized = path.to_str().ok_or(Error::Verification)?.replace('\\', "/");
                if !expected.contains(&normalized) {
                    return Err(Error::Verification);
                }
                count += 1;
            } else {
                return Err(Error::Verification);
            }
        }
    }
    if count != expected.len() {
        return Err(Error::Verification);
    }
    Ok(())
}
/// The top level holds only the verified resource directories and the two receipts.
pub(super) async fn only_declared(root: &Path, directories: &HashSet<String>) -> Result<(), Error> {
    let mut entries = tokio::fs::read_dir(root).await.map_err(|_| Error::Io)?;
    while let Some(entry) = entries.next_entry().await.map_err(|_| Error::Io)? {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| Error::Verification)?;
        let kind = entry.file_type().await.map_err(|_| Error::Io)?;
        if !((kind.is_dir() && directories.contains(&name))
            || (kind.is_file() && [directory::SUMMARY, directory::RESOURCES].contains(&&*name)))
        {
            return Err(Error::Verification);
        }
    }
    Ok(())
}
