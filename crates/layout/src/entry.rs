//! The planned files of one export.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One file to publish: the verified local export path and its stable key.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub local: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub content_type: String,
    pub source: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub class_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Unique keys, resources in the order of their location without the content hash.
    pub entries: Vec<Entry>,
    /// Outputs whose content equals an already planned key (not uploaded twice).
    pub deduplicated: usize,
    /// Outputs that needed a `__dupN` suffix.
    pub renamed: usize,
    /// Sources of failed resources left out under `max_failed_resources`, in the same order.
    pub failed_sources: Vec<String>,
    /// Their locations without the content hash, except those of which another version succeeded.
    pub(crate) failed_locations: HashSet<String>,
}
