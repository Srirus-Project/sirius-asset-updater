//! Identity of cached entries: everything that can change a decoded output.
use super::{fingerprint, Budget, Cache};
use crate::{
    export::{err, media::Strategy, ExportConfig},
    Error,
};
use sha2::{Digest, Sha256};
use sirius_asset_catalog::{AssetReceipt, Snapshot};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

impl Cache {
    pub(in crate::export) fn open(
        config: &ExportConfig,
        input: &Path,
        output: &Path,
        snapshot: &Snapshot,
        key: u64,
    ) -> Result<Option<Self>, Error> {
        let Some(root) = &config.cache_directory else {
            return Ok(None);
        };
        fs::create_dir_all(root).map_err(err)?;
        if !fs::symlink_metadata(root).map_err(err)?.is_dir() {
            return Err(Error::Config);
        }
        let root = fs::canonicalize(root).map_err(err)?;
        if [input, output]
            .iter()
            .any(|p| root.starts_with(p) || p.starts_with(&root))
        {
            return Err(Error::Config);
        }
        let guard = crate::cache::Guard::acquire(&root)?;
        let binary = fs::canonicalize(std::env::current_exe().map_err(err)?).map_err(err)?;
        let ffmpeg = if config.raw_only() {
            None
        } else {
            Some(executable(&config.ffmpeg)?)
        };
        let split = config
            .split_acb_xor_env
            .as_ref()
            .map(|name| std::env::var(name).map_err(|_| Error::Secret))
            .transpose()?;
        // Only this digest reaches entry names/metadata. Never persist secret values.
        let scope = fingerprint(&(
            1u8,
            snapshot.region.unwrap_or_default(),
            &snapshot.environment,
            (&snapshot.platform, &snapshot.effective_cdn_root),
            &snapshot.client_version,
            &snapshot.protocol_version,
            (
                &config.selection,
                &config.read_kinds,
                &config.raw_bundles,
                &config.cri,
            ),
            &config.image,
            (
                &config.audio,
                config.video,
                config.media_backend,
                Strategy::from(config.media_backend).identity(),
            ),
            key,
            split,
            &config.cache_revision,
            file_hash(&binary, &config.cancel)?,
            ffmpeg
                .as_ref()
                .map(|p| file_hash(p, &config.cancel))
                .transpose()?,
        ))?;
        let cache = Self {
            root,
            scope,
            limit: config.max_resource_output_bytes,
            max_bytes: config.cache_max_bytes,
            max_entries: config.cache_max_entries,
            budget: Mutex::new(Budget::default()),
            cancel: config.cancel.clone(),
            _guard: guard,
        };
        cache.scan_and_prune()?;
        Ok(Some(cache))
    }
    pub(in crate::export) fn identity(
        &self,
        asset: &AssetReceipt,
        dependencies: &BTreeMap<String, String>,
    ) -> Result<String, Error> {
        fingerprint(&(
            &self.scope,
            &asset.relative_path,
            asset.provider,
            &asset.stored_sha256,
            asset.decrypted,
            dependencies,
        ))
    }
}
fn executable(path: &Path) -> Result<PathBuf, Error> {
    if path.is_absolute() || path.components().count() > 1 {
        return fs::canonicalize(path).map_err(err);
    }
    let search = std::env::var_os("PATH").ok_or(Error::Config)?;
    for directory in std::env::split_paths(&search) {
        let candidate = directory.join(path);
        if is_executable_file(&candidate) {
            return fs::canonicalize(candidate).map_err(err);
        }
        #[cfg(windows)]
        if path.extension().is_none() {
            let candidate = candidate.with_extension("exe");
            if is_executable_file(&candidate) {
                return fs::canonicalize(candidate).map_err(err);
            }
        }
    }
    Err(Error::Config)
}
fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
fn file_hash(path: &Path, cancel: &AtomicBool) -> Result<String, Error> {
    let mut file = fs::File::open(path).map_err(err)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = file.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hex::encode(hash.finalize()))
}
