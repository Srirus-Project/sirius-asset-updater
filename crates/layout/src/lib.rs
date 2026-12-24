//! Stable, human-readable storage keys for an export (`layout: stable`).
//!
//! The export itself keeps numbered resource directories (names from game data never become
//! local filesystem paths). This crate maps each verified output to the key a developer would
//! look for, following the original Haruki updater's `by_category` export
//! (`Haruki-Sekai-Asset-Updater@3d33ed03:crates/sekai-asset-pipeline/src/export/paths.rs`):
//!
//! - Unity objects: the container path without the configured prefix, with the output extension
//!   (`Assets/AddressableResources/Adv/x/back.png` -> `adv/x/back.png`). Other objects of the same
//!   container go to `<container stem>.assets/<type dir>/<object stem>.<ext>`; a MonoBehaviour
//!   named like its container, the single MonoBehaviour of an `.asset`, the single TextAsset of a
//!   text file and the single Texture2D named like its container stay flat; fonts sit next to the
//!   container. Objects without a container go to `_bundles/<bundle>/<type dir>/`.
//! - CRI resources (`cri_assets_cri/...`, hash suffix removed): ACB tracks and the structures of
//!   interactive cues are named by cue in a directory per ACB, USM outputs sit next to each other as
//!   `<stem>.<ext>`.
//! - Raw bundles keep their path in the export, `<output_prefix>/<bundle path>`.
//! - Collisions resolve in the order of the bundle paths without their content hash: byte-identical
//!   content is written once, different content gets `__dup2`, `__dup3`, ... (the original resolved
//!   in processing order).
//!
//! Every key is re-checked with the same rules as local export paths before use.
//!
//! Planning is a pure function of the export records and the cue names. This crate does no IO: the
//! caller reads both from the export directory.
mod carried;
mod census;
mod claim;
mod class_names;
mod container;
mod content_type;
mod cri_keys;
mod entry;
mod names;
mod object_keys;
mod options;
mod order;
mod plan;

pub use content_type::content_type;
pub use cri_keys::CueNames;
pub use entry::{Entry, Plan};
pub use options::Options;
pub use plan::plan_resources;

#[cfg(test)]
mod tests;
