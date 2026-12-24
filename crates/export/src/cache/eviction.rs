//! Size and entry limits: inventory, least recently used eviction and leftovers.
use super::Cache;
use crate::err;
use sirius_asset_core::{cancel, Error};
use std::{collections::BTreeMap, fs, path::Path, sync::atomic::AtomicBool, time::SystemTime};

#[derive(Default)]
pub(super) struct Budget {
    pub(super) entries: BTreeMap<String, (u64, SystemTime)>,
    pub(super) bytes: u64,
}
impl Cache {
    pub(super) fn scan_and_prune(&self) -> Result<(), Error> {
        let mut budget = self.budget.lock().map_err(|_| Error::Verification)?;
        *budget = Budget::default();
        for entry in fs::read_dir(&self.root).map_err(err)? {
            cancel::check(&self.cancel)?;
            let entry = entry.map_err(err)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".pending-export-") {
                remove_managed(&entry.path())?;
            } else if is_entry(&name) {
                let bytes = tree_size(&entry.path(), &self.cancel)?;
                let accessed = fs::symlink_metadata(entry.path().join("entry.json"))
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                budget.bytes = budget.bytes.checked_add(bytes).ok_or(Error::Size)?;
                budget.entries.insert(name, (bytes, accessed));
            }
        }
        self.make_room(&mut budget, None, 0, 0)
    }
    pub(super) fn make_room(
        &self,
        budget: &mut Budget,
        replacing: Option<&str>,
        bytes: u64,
        count: usize,
    ) -> Result<(), Error> {
        loop {
            let old = replacing.and_then(|id| budget.entries.get(id));
            let desired_bytes = budget
                .bytes
                .checked_sub(old.map_or(0, |v| v.0))
                .and_then(|n| n.checked_add(bytes))
                .ok_or(Error::Size)?;
            let desired_count = budget.entries.len() - usize::from(old.is_some()) + count;
            if self.max_bytes.is_none_or(|limit| desired_bytes <= limit)
                && self.max_entries.is_none_or(|limit| desired_count <= limit)
            {
                return Ok(());
            }
            cancel::check(&self.cancel)?;
            let Some(id) = budget
                .entries
                .iter()
                .filter(|(id, _)| Some(id.as_str()) != replacing)
                .min_by_key(|(id, (_, time))| (*time, *id))
                .map(|(id, _)| id.clone())
            else {
                return Err(Error::Size);
            };
            remove_managed(&self.root.join(&id))?;
            let removed = budget.entries.remove(&id).ok_or(Error::Verification)?;
            budget.bytes -= removed.0;
        }
    }
}
/// Whether a file name in the cache directory is the one of an entry, which counts and can be evicted. Everything
/// else there is left alone. Digits in uppercase count too, although entries are written in lowercase.
fn is_entry(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}
fn remove_managed(path: &Path) -> Result<(), Error> {
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if meta.is_dir() {
        fs::remove_dir_all(path).map_err(err)
    } else {
        fs::remove_file(path).map_err(err)
    }
}
pub(super) fn tree_size(root: &Path, stop: &AtomicBool) -> Result<u64, Error> {
    let mut pending = vec![root.to_owned()];
    let mut bytes = 0u64;
    while let Some(path) = pending.pop() {
        cancel::check(stop)?;
        let meta = fs::symlink_metadata(&path).map_err(err)?;
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(err)? {
                pending.push(entry.map_err(err)?.path());
            }
        } else {
            bytes = bytes.checked_add(meta.len()).ok_or(Error::Size)?;
        }
    }
    Ok(bytes)
}
