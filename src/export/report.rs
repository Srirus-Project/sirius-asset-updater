//! Records of `resources.jsonl`: one report per resource and one record per output file.
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct OutputRecord {
    pub(crate) path: String,
    pub(crate) kind: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) object: Option<ObjectIdentity>,
}
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ObjectIdentity {
    pub(crate) source_file: String,
    pub(crate) path_id: i64,
    pub(crate) class_id: i32,
    pub(crate) name: Option<String>,
    pub(crate) container: Option<String>,
}
#[derive(Clone, Default, Deserialize, Serialize)]
pub(crate) struct ResourceReport {
    #[serde(default)]
    pub(crate) cache_hit: bool,
    pub(crate) source: String,
    pub(crate) output_directory: String,
    pub(crate) source_sha256: String,
    pub(crate) objects: usize,
    pub(crate) selected_objects: usize,
    pub(crate) skipped_objects: usize,
    pub(crate) outputs: Vec<OutputRecord>,
    pub(crate) errors: Vec<String>,
}
impl ResourceReport {
    pub(super) fn output_bytes(&self) -> u64 {
        self.outputs.iter().map(|output| output.bytes).sum()
    }
}
