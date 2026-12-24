//! The download client against a fake Game API and CDN. Only these tests and `flow` may build a client
//! for a plaintext CDN; every other layer starts from the `publication` of the testkit.
use super::{config, global_config};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

mod assets;
mod cache;
mod config;
mod global;
mod network;
mod proxy;
mod publication;
mod refresh;
mod testkit;
pub(super) mod upstream;

/// All files below `directory` by their relative path.
fn files(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(directory).unwrap().to_path_buf();
                files.insert(name, std::fs::read(path).unwrap());
            }
        }
    }
    files
}
