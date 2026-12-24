//! Records of `resources.jsonl`: one report per resource and one record per output file.
use serde::{Deserialize, Serialize};
use sirius_asset_files::digest::is_sha256;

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
    /// The CDN did not have this file, see [`ResourceReport::missing`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}
impl ResourceReport {
    /// A file that the download had to leave out. It is a failed resource without anything to describe,
    /// not even a digest.
    pub fn missing(source: &str, output_directory: String, http_status: u16) -> Self {
        Self {
            source: source.into(),
            output_directory,
            errors: vec![format!(
                "the CDN does not have this file (HTTP status {http_status})"
            )],
            missing: true,
            ..Self::default()
        }
    }
    /// Whether the record says what it has to say about its source, and nothing that cannot be true.
    pub(crate) fn describes_source(&self) -> bool {
        if !self.missing {
            return is_sha256(&self.source_sha256);
        }
        !self.errors.is_empty()
            && self.source_sha256.is_empty()
            && self.outputs.is_empty()
            && [self.objects, self.selected_objects, self.skipped_objects] == [0; 3]
            && self.raw_bundle.is_none()
    }
    pub fn output_bytes(&self) -> u64 {
        self.outputs.iter().map(|output| output.bytes).sum()
    }
}

/// Why an export copies a bundle. Its record says so if the export includes dependencies, because the
/// patterns do not explain all copies then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The patterns select it.
    Selected,
    /// They do not, but another copied bundle needs it.
    Dependency,
}
