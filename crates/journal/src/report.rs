//! Records of `resources.jsonl`: one report per resource and one record per output file.
use crate::raw_bundles::Reason;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct OutputRecord {
    pub path: String,
    pub kind: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<ObjectIdentity>,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct ObjectIdentity {
    pub source_file: String,
    pub path_id: i64,
    pub class_id: i32,
    pub name: Option<String>,
    pub container: Option<String>,
}
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct ResourceReport {
    #[serde(default)]
    pub cache_hit: bool,
    pub source: String,
    pub output_directory: String,
    pub source_sha256: String,
    pub objects: usize,
    pub selected_objects: usize,
    pub skipped_objects: usize,
    pub outputs: Vec<OutputRecord>,
    pub errors: Vec<String>,
    /// Why the export copied this bundle, if its settings include dependencies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_bundle: Option<Reason>,
}
impl ResourceReport {
    pub fn output_bytes(&self) -> u64 {
        self.outputs.iter().map(|output| output.bytes).sum()
    }
}
