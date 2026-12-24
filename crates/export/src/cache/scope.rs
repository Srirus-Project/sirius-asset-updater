//! Scope of the cached entries: everything besides the resource itself that can change a decoded output.
use super::{fingerprint, Cache};
use crate::{err, file_err, ExportConfig};
use sirius_asset_catalog::Snapshot;
use sirius_asset_core::Error;
use sirius_asset_files::{
    digest::{file_blocking, Expect},
    lock::Guard,
    lru::Inventory,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
};

impl Cache {
    pub(crate) fn open(
        config: &ExportConfig,
        cancel: &Arc<AtomicBool>,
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
        let guard = Guard::acquire(&root)?;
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
        let digest = |path: &Path| {
            let digested = file_blocking(path, Expect::Any, cancel).map_err(file_err)?;
            Ok::<_, Error>(digested.sha256)
        };
        // Only this digest reaches entry names/metadata. Never persist secret values.
        let mut scope = fingerprint(&(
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
                config.strategy().identity(),
            ),
            key,
            split,
            &config.cache_revision,
            digest(&binary)?,
            ffmpeg.as_deref().map(digest).transpose()?,
        ))?;
        // Newer options change the scope only when they are used, so that other entries stay valid.
        if !config.image_rules.is_empty() {
            scope = fingerprint(&(scope, "image_rules", &config.image_rules))?;
        }
        if !config.live2d.is_default() {
            scope = fingerprint(&(scope, "live2d", &config.live2d))?;
        }
        let cache = Self {
            root,
            scope,
            limit: config.max_resource_output_bytes,
            limits: config.cache_limits(),
            budget: Mutex::new(Inventory::default()),
            cancel: cancel.clone(),
            _guard: guard,
        };
        cache.scan_and_prune()?;
        Ok(Some(cache))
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
