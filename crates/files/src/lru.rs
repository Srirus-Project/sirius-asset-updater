//! Limits of a cache directory: what it holds and which entries go first, the least recently used ones.
//!
//! An entry is whatever has a name of 64 hexadecimal digits, normally a directory. It was used last when its
//! marker, a file inside of it, was modified. Everything else in the directory is left alone.
use crate::FileError;
use sirius_asset_core::cancel;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    fs,
    path::Path,
    sync::atomic::AtomicBool,
    time::SystemTime,
};

/// The largest number of entries that a limit may name.
const MAX_ENTRIES: usize = 1_000_000;

/// How much a cache may hold. `None` does not limit it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub bytes: Option<u64>,
    pub entries: Option<usize>,
}
impl Limits {
    pub fn any(&self) -> bool {
        self.bytes.is_some() || self.entries.is_some()
    }
    /// A limit of zero is a mistake rather than a way to switch the cache off.
    pub fn is_valid(&self) -> bool {
        self.bytes != Some(0)
            && self
                .entries
                .is_none_or(|entries| (1..=MAX_ENTRIES).contains(&entries))
    }
    fn hold(&self, bytes: u64, entries: usize) -> bool {
        self.bytes.is_none_or(|limit| bytes <= limit)
            && self.entries.is_none_or(|limit| entries <= limit)
    }
}

/// The entries of a cache by their names, with their sizes and the times of their last use.
#[derive(Debug, Default)]
pub struct Inventory {
    entries: BTreeMap<String, (u64, SystemTime)>,
    bytes: u64,
}
impl Inventory {
    /// Reads the directory. An entry without its marker counts as the oldest.
    pub fn scan(root: &Path, marker: &str, stop: &AtomicBool) -> Result<Self, FileError> {
        let mut inventory = Self::default();
        for entry in fs::read_dir(root)? {
            check(stop)?;
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_entry(&name) {
                continue;
            }
            let bytes = tree_size(&entry.path(), stop)?;
            let used = fs::symlink_metadata(entry.path().join(marker))
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            inventory.insert(name, bytes, used)?;
        }
        Ok(inventory)
    }
    pub fn entries(&self) -> &BTreeMap<String, (u64, SystemTime)> {
        &self.entries
    }
    /// The size of all entries together.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    /// Adds an entry or replaces the one with the same name.
    pub fn insert(&mut self, name: String, bytes: u64, used: SystemTime) -> Result<(), FileError> {
        self.bytes = self.bytes.checked_add(bytes).ok_or(FileError::TooLong)?;
        if let Some((replaced, _)) = self.entries.insert(name, (bytes, used)) {
            self.bytes -= replaced;
        }
        Ok(())
    }
    /// Notes another use of an entry. Only [`mark_used`] keeps it for a later [`Self::scan`].
    pub fn used(&mut self, name: &str, time: SystemTime) {
        if let Some(entry) = self.entries.get_mut(name) {
            entry.1 = time;
        }
    }
    /// Deletes the least recently used entries below `root` until the others are within the limits,
    /// together with an `incoming` entry of this name and size. The entry that it replaces is neither
    /// counted nor deleted, and those that `keep` accepts are not deleted either. Without enough others
    /// the limits do not hold in the end, and the result is false.
    pub fn make_room(
        &mut self,
        root: &Path,
        limits: Limits,
        incoming: Option<(&str, u64)>,
        keep: impl Fn(&str) -> bool,
        stop: &AtomicBool,
    ) -> Result<bool, FileError> {
        let (names, enough) = self.excess(limits, incoming, keep)?;
        for name in names {
            check(stop)?;
            delete(&root.join(&name))?;
            if let Some((bytes, _)) = self.entries.remove(&name) {
                self.bytes -= bytes;
            }
        }
        Ok(enough)
    }
    /// What [`Self::make_room`] deletes, in this order, and its result. Entries of the same time go in the
    /// order of their names.
    fn excess(
        &self,
        limits: Limits,
        incoming: Option<(&str, u64)>,
        keep: impl Fn(&str) -> bool,
    ) -> Result<(Vec<String>, bool), FileError> {
        let (mut bytes, mut count) = (self.bytes, self.entries.len());
        if let Some((name, added)) = incoming {
            if let Some((replaced, _)) = self.entries.get(name) {
                bytes -= replaced;
                count -= 1;
            }
            bytes = bytes.checked_add(added).ok_or(FileError::TooLong)?;
            count += 1;
        }
        let mut names = Vec::new();
        if limits.hold(bytes, count) {
            return Ok((names, true));
        }
        let mut oldest: BinaryHeap<_> = self
            .entries
            .iter()
            .filter(|(name, _)| incoming.is_none_or(|(new, _)| new != *name) && !keep(name))
            .map(|(name, (bytes, used))| Reverse((*used, name, *bytes)))
            .collect();
        while !limits.hold(bytes, count) {
            let Some(Reverse((_, name, freed))) = oldest.pop() else {
                return Ok((names, false));
            };
            names.push(name.clone());
            bytes -= freed;
            count -= 1;
        }
        Ok((names, true))
    }
}

/// Sets the time that [`Inventory::scan`] reads as the last use.
pub fn mark_used(marker: &Path, time: SystemTime) -> Result<(), FileError> {
    let file = fs::OpenOptions::new().write(true).open(marker)?;
    Ok(file.set_modified(time)?)
}

/// Deletes a file, a link or a whole directory. Links are never followed.
pub fn delete(path: &Path) -> Result<(), FileError> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// The length of all files below a path. Links count with their own length and are not followed.
pub fn tree_size(root: &Path, stop: &AtomicBool) -> Result<u64, FileError> {
    let mut pending = vec![root.to_owned()];
    let mut bytes = 0u64;
    while let Some(path) = pending.pop() {
        check(stop)?;
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        } else {
            bytes = bytes
                .checked_add(metadata.len())
                .ok_or(FileError::TooLong)?;
        }
    }
    Ok(bytes)
}

/// Digits in uppercase count too, although entries are written in lowercase.
fn is_entry(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check(stop: &AtomicBool) -> Result<(), FileError> {
    cancel::check(stop).map_err(|_| FileError::Cancelled)
}

#[cfg(test)]
mod tests;
