//! `summary.json`: the recorded options and totals of one export.
use crate::{
    options::{
        live2d::Live2dExport, media_backend, read_kinds, AudioFormats, CriExport, ImageFormats,
        ImageRule, Selection, VideoExport,
    },
    raw_bundles,
};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{region::Region, stored::is_zero};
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
    pub selection: Selection,
    #[serde(default)]
    pub read_kinds: read_kinds::Policy,
    #[serde(default)]
    pub cri: CriExport,
    #[serde(default)]
    pub raw_bundles: Option<raw_bundles::Config>,
    #[serde(default)]
    pub image: ImageFormats,
    /// The formats of pictures from some containers, in place of `image`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_rules: Vec<ImageRule>,
    /// The patterns of those rules that have decided about no picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unused_image_rules: Vec<String>,
    #[serde(default, skip_serializing_if = "Live2dExport::is_default")]
    pub live2d: Live2dExport,
    #[serde(default)]
    pub audio: AudioFormats,
    #[serde(default)]
    pub video: VideoExport,
    #[serde(default)]
    pub media_backend: media_backend::Backend,
    #[serde(default)]
    pub selected_unity_objects: usize,
    #[serde(default)]
    pub skipped_unity_objects: usize,
    pub schema_version: u8,
    pub region: Region,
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
    /// Those of the failed resources that the CDN did not have.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub missing: usize,
    pub output_files: usize,
    pub output_bytes: u64,
    pub payloads: BTreeMap<String, usize>,
    pub retained: bool,
}
