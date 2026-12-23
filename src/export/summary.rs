//! `summary.json`: the recorded options and totals of one export.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Deserialize, Serialize)]
pub struct ExportSummary {
    #[serde(default)]
    pub ffi_conversions: usize,
    #[serde(default)]
    pub media_fallbacks: usize,
    #[serde(default)]
    pub media_retries: usize,
    pub full_catalog: bool,
    #[serde(default)]
    pub full_export: bool,
    #[serde(default)]
    pub selection: crate::export_options::Selection,
    #[serde(default)]
    pub read_kinds: crate::read_policy::Policy,
    #[serde(default)]
    pub cri: crate::export_options::CriExport,
    #[serde(default)]
    pub raw_bundles: Option<crate::raw_bundles::Config>,
    #[serde(default)]
    pub image: crate::export_options::ImageFormats,
    #[serde(default)]
    pub audio: crate::export_options::AudioFormats,
    #[serde(default)]
    pub video: crate::export_options::VideoExport,
    #[serde(default)]
    pub media_backend: crate::media_backend::Backend,
    #[serde(default)]
    pub selected_unity_objects: usize,
    #[serde(default)]
    pub skipped_unity_objects: usize,
    pub schema_version: u8,
    pub region: crate::region::Region,
    pub platform: String,
    pub complete: bool,
    pub input_files: usize,
    pub catalog_files: usize,
    pub unity_objects: usize,
    pub catalog_sha256: String,
    #[serde(default)]
    pub cache_hits: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub output_files: usize,
    pub output_bytes: u64,
    pub payloads: BTreeMap<String, usize>,
    pub retained: bool,
}
