//! The cache of downloaded files, before their decryption. Cache entries are never publications.
mod eviction;
mod identity;

pub(crate) use identity::Scope;

use crate::config::AssetConfig;
use serde::{Deserialize, Serialize};
use sirius_asset_core::{log, Error};
use sirius_asset_files::{
    copy,
    digest::Digested,
    lock::Guard,
    lru::{self, Limits},
    staged, FileError,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tokio::io::AsyncReadExt;

/// Describes the data of an entry. Its modification time is the last use of the entry.
const METADATA: &str = "metadata.json";

/// The cache directory of one run, which nobody else uses until this value is dropped.
pub(crate) struct Cache {
    root: PathBuf,
    limits: Limits,
    /// The entries of the current plan. The limits never remove them.
    plan: BTreeSet<String>,
    _guard: Guard,
}
impl Cache {
    /// None if the configuration has no cache.
    pub(crate) fn open(config: &AssetConfig) -> Result<Option<Self>, Error> {
        let Some(root) = &config.cache_directory else {
            return Ok(None);
        };
        Ok(Some(Self {
            _guard: lock(root)?,
            root: root.clone(),
            limits: config.cache_limits(),
            plan: BTreeSet::new(),
        }))
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    /// Names the entries of all files that the run is about to obtain.
    pub(crate) fn protect(&mut self, plan: impl Iterator<Item = String>) {
        self.plan = plan.collect();
    }
    /// Records a hit for the order in which the limits remove entries. Without limits nothing reads it. The
    /// file itself is of use without the record.
    pub(crate) fn mark_used(&self, id: &str) {
        if !self.limits.any() {
            return;
        }
        let marker = self.root.join(id).join(METADATA);
        if let Err(error) = lru::mark_used(&marker, SystemTime::now()) {
            tracing::warn!(
                target: log::UPDATE,
                stage = "cache_use_not_recorded",
                error_code = Error::from(error).code(),
                "Last use of a cached file was not recorded; the limits may remove it too early"
            );
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    bytes: u64,
    sha256: String,
}
pub(crate) async fn restore(
    root: &Path,
    id: &str,
    destination: &Path,
    limit: u64,
) -> Result<Option<Digested>, Error> {
    let entry = root.join(id);
    if !regular_directory(&entry).await {
        return Ok(None);
    }
    let meta_path = entry.join(METADATA);
    if !regular_file(&meta_path).await {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    tokio::fs::File::open(meta_path)
        .await
        .map_err(|_| Error::Io)?
        .take(4097)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| Error::Io)?;
    if bytes.len() > 4096 {
        return Ok(None);
    }
    let Ok(metadata) = sonic_rs::from_slice::<Metadata>(&bytes) else {
        return Ok(None);
    };
    if metadata.bytes == 0 || metadata.bytes > limit || metadata.sha256.len() != 64 {
        return Ok(None);
    }
    let source = entry.join("data");
    if !regular_file(&source).await {
        return Ok(None);
    }
    let mut source = tokio::fs::File::open(source).await.map_err(|_| Error::Io)?;
    if source.metadata().await.map_err(|_| Error::Io)?.len() != metadata.bytes {
        return Ok(None);
    }
    let mut target = staged::create_file(destination)?;
    let restored = match copy::exact(&mut source, &mut target, metadata.bytes).await {
        Ok(restored) if restored.sha256 == metadata.sha256 => restored,
        Ok(_) | Err(FileError::TooLong | FileError::Changed) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    target.sync_all().await.map_err(|_| Error::Io)?;
    Ok(Some(restored))
}
async fn regular_directory(path: &Path) -> bool {
    tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|m| m.is_dir())
}
async fn regular_file(path: &Path) -> bool {
    tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|m| m.is_file())
}
pub(crate) struct Pending {
    directory: tempfile::TempDir,
    target: PathBuf,
}
impl Pending {
    /// Capture downloaded bytes before in-place decryption. Commit only after the
    /// selected provider's validation succeeds; errors/cancellation discard this copy.
    pub(crate) async fn prepare(
        root: &Path,
        id: &str,
        source: &Path,
        downloaded: &Digested,
    ) -> Result<Self, Error> {
        tokio::fs::create_dir_all(root)
            .await
            .map_err(|_| Error::Io)?;
        let directory = staged::directory(root, ".pending-download-")?;
        tokio::fs::copy(source, directory.path().join("data"))
            .await
            .map_err(|_| Error::Io)?;
        // Windows FlushFileBuffers requires a writable handle, even for a
        // file just copied successfully. Opening with write does not truncate it.
        tokio::fs::OpenOptions::new()
            .write(true)
            .open(directory.path().join("data"))
            .await
            .map_err(|_| Error::Io)?
            .sync_all()
            .await
            .map_err(|_| Error::Io)?;
        let metadata = sonic_rs::to_vec(&Metadata {
            bytes: downloaded.bytes,
            sha256: downloaded.sha256.clone(),
        })
        .map_err(|_| Error::Io)?;
        staged::write(&directory.path().join(METADATA), &metadata).await?;
        sync_directory(directory.path()).await?;
        Ok(Self {
            directory,
            target: root.join(id),
        })
    }
    pub(crate) async fn commit(self) -> Result<(), Error> {
        // Replacing a corrupt managed entry is safe: the name is a computed SHA-256,
        // never a path from the catalog. There is no shared mutable publication here.
        if let Ok(meta) = tokio::fs::symlink_metadata(&self.target).await {
            if meta.is_dir() {
                tokio::fs::remove_dir_all(&self.target)
                    .await
                    .map_err(|_| Error::Io)?;
            } else {
                tokio::fs::remove_file(&self.target)
                    .await
                    .map_err(|_| Error::Io)?;
            }
        }
        tokio::fs::rename(self.directory.path(), &self.target)
            .await
            .map_err(|_| Error::Io)?;
        sync_directory(self.target.parent().ok_or(Error::Io)?).await
    }
}

async fn sync_directory(path: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    tokio::fs::File::open(path)
        .await
        .map_err(|_| Error::Io)?
        .sync_all()
        .await
        .map_err(|_| Error::Io)?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Takes ownership of the cache and reaps its generated temporary names, which a killed process left behind.
fn lock(root: &Path) -> Result<Guard, Error> {
    let guard = Guard::acquire(root)?;
    for entry in std::fs::read_dir(root).map_err(|_| Error::Io)? {
        let entry = entry.map_err(|_| Error::Io)?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // tempfile uses six alphanumeric suffix characters. Retain unrelated names,
        // including decoded-export cache staging and operator-created directories.
        let suffix = name
            .strip_prefix(".pending-download-")
            .or_else(|| name.strip_prefix(".pending-"));
        if !suffix.is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric())) {
            continue;
        }
        let kind = entry.file_type().map_err(|_| Error::Io)?;
        if kind.is_dir() {
            std::fs::remove_dir_all(entry.path()).map_err(|_| Error::Io)?;
        } else if kind.is_file() || kind.is_symlink() {
            std::fs::remove_file(entry.path()).map_err(|_| Error::Io)?;
        }
    }
    Ok(guard)
}

#[cfg(all(test, unix))]
mod guard_tests {
    use super::*;
    use sirius_asset_files::digest;
    use sirius_asset_testkit::child;

    #[test]
    fn download_cache_recovers_after_process_kill() {
        const ENV: &str = "SIRIUS_TEST_CACHE_CRASH_DIRECTORY";
        if let Some(root) = std::env::var_os(ENV) {
            let root = PathBuf::from(root);
            let _guard = lock(&root).unwrap();
            let source = root.parent().unwrap().join("source");
            let downloaded = Digested {
                bytes: 17,
                sha256: digest::sha256(b"verified resource"),
                prefix: b"verified".to_vec(),
            };
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                Pending::prepare(&root, &"a".repeat(64), &source, &downloaded)
                    .await
                    .unwrap()
                    .commit()
                    .await
                    .unwrap();
                let _pending = Pending::prepare(&root, &"b".repeat(64), &source, &downloaded)
                    .await
                    .unwrap();
                std::fs::write(root.parent().unwrap().join("ready"), b"ready").unwrap();
                std::thread::sleep(std::time::Duration::from_secs(60));
            });
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        std::fs::write(temp.path().join("source"), b"verified resource").unwrap();
        let mut child =
            child::command(module_path!(), "download_cache_recovers_after_process_kill")
                .env(ENV, &root)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
        assert_eq!(child::selected_tests(child.stdout.as_mut().unwrap()), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !temp.path().join("ready").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let ready = temp.path().join("ready").exists();
        let busy = matches!(lock(&root), Err(Error::Busy));
        let killed = child.kill();
        let status = child.wait().unwrap();
        assert!(ready, "child never prepared crash fixture");
        assert!(busy);
        killed.unwrap();
        assert!(!status.success());
        // Unknown directories and decoded-export staging are not download-owned names.
        for name in [".pending-operator", ".pending-export-Ab1234"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        std::fs::create_dir(root.join(".pending-Ab1234")).unwrap();
        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep"), b"unrelated").unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".pending-download-Cd5678")).unwrap();
        let _guard = lock(&root).unwrap();
        assert!(!root.join(".pending-Ab1234").exists());
        assert!(!root.join(".pending-download-Cd5678").exists());
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"unrelated");
        for name in [".pending-operator", ".pending-export-Ab1234"] {
            assert!(root.join(name).is_dir());
        }
        assert!(!std::fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".pending-download-")));
        let destination = temp.path().join("restored");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        assert!(runtime
            .block_on(restore(&root, &"a".repeat(64), &destination, 1024))
            .unwrap()
            .is_some());
        assert_eq!(std::fs::read(&destination).unwrap(), b"verified resource");
        assert!(runtime
            .block_on(restore(&root, &"b".repeat(64), &destination, 1024))
            .unwrap()
            .is_none());
    }
}
