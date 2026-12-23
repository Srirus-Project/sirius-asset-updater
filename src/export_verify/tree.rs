//! The export directory on disk: regular files only, with exactly the declared names and contents.
use super::MAX_RESOURCES;
use crate::Error;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use tokio::io::AsyncReadExt;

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
pub(super) async fn file_hash(path: &Path, expected: u64) -> Result<String, Error> {
    regular(path, false).await?;
    let mut file = tokio::fs::File::open(path).await.map_err(|_| Error::Io)?;
    let before = file.metadata().await.map_err(|_| Error::Io)?;
    if before.len() != expected {
        return Err(Error::Verification);
    }
    let mut hasher = Sha256::new();
    let mut count = 0_u64;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).await.map_err(|_| Error::Io)?;
        if n == 0 {
            break;
        }
        count = count.checked_add(n as u64).ok_or(Error::Verification)?;
        if count > expected {
            return Err(Error::Verification);
        }
        hasher.update(&buffer[..n]);
    }
    let after = file.metadata().await.map_err(|_| Error::Io)?;
    if count != expected
        || after.len() != expected
        || before.modified().ok() != after.modified().ok()
    {
        return Err(Error::Verification);
    }
    Ok(hex::encode(hasher.finalize()))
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
            || (kind.is_file() && matches!(name.as_str(), "summary.json" | "resources.jsonl")))
        {
            return Err(Error::Verification);
        }
    }
    Ok(())
}
