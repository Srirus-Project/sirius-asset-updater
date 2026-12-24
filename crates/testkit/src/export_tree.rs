//! Finished exports: numbered resource directories, `resources.jsonl` and a `summary.json` of
//! schema 4 whose totals agree with them.
use crate::sha256;
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

/// What an export produced.
pub struct Export {
    pub region: String,
    pub platform: String,
    pub catalog_sha256: String,
    /// The first resource gets the directory `00000`.
    pub resources: Vec<Resource>,
}

pub struct Resource {
    /// Path of the exported file in the download, different for every resource.
    pub source: String,
    pub source_sha256: String,
    /// Unity objects in the source, all of them selected.
    pub objects: usize,
    pub outputs: Vec<Output>,
    /// With an error the resource failed: its outputs count, but its directory does not exist.
    pub errors: Vec<String>,
    /// The download had to leave this file out.
    pub missing: bool,
}

pub struct Output {
    /// Path below the directory of the resource.
    pub path: String,
    pub kind: String,
    pub bytes: Vec<u8>,
    pub object: Option<Object>,
}

/// The Unity object an output comes from.
#[derive(Clone, Serialize)]
pub struct Object {
    pub source_file: String,
    pub path_id: i64,
    pub class_id: i32,
    pub name: Option<String>,
    pub container: Option<String>,
}

impl Resource {
    /// A successful resource with one object for every output that names one.
    pub fn new(source: &str, outputs: Vec<Output>) -> Self {
        Self {
            source: source.into(),
            source_sha256: "a".repeat(64),
            objects: outputs.iter().filter(|o| o.object.is_some()).count(),
            outputs,
            errors: Vec::new(),
            missing: false,
        }
    }

    /// A file that the CDN answered with status 404.
    pub fn missing(source: &str) -> Self {
        Self {
            source_sha256: String::new(),
            errors: vec!["the CDN does not have this file (HTTP status 404)".into()],
            missing: true,
            ..Self::new(source, Vec::new())
        }
    }
}

impl Output {
    pub fn new(path: &str, kind: &str, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            path: path.into(),
            kind: kind.into(),
            bytes: bytes.into(),
            object: None,
        }
    }
}

/// A complete export of one resource with one output of 16 bytes, in a directory of its own.
pub fn fixture() -> tempfile::TempDir {
    let output = Output::new("payload.bin", "binary", *b"synthetic export");
    let mut resource = Resource::new("synthetic.bundle", vec![output]);
    resource.objects = 1;
    let export = Export {
        region: "jp".into(),
        platform: "iOS".into(),
        catalog_sha256: "b".repeat(64),
        resources: vec![resource],
    };
    let directory = tempfile::tempdir().unwrap();
    export.write(directory.path());
    directory
}

/// A line of `resources.jsonl`, field by field as the exporter writes it.
#[derive(Serialize)]
struct Report<'a> {
    cache_hit: bool,
    source: &'a str,
    output_directory: String,
    source_sha256: &'a str,
    objects: usize,
    selected_objects: usize,
    skipped_objects: usize,
    outputs: Vec<Record<'a>>,
    errors: &'a [String],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
}

#[derive(Serialize)]
struct Record<'a> {
    path: &'a str,
    kind: &'a str,
    bytes: usize,
    sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    object: Option<&'a Object>,
}

/// `summary.json`, field by field as well.
#[derive(Serialize)]
struct Summary<'a> {
    ffi_conversions: usize,
    media_fallbacks: usize,
    media_retries: usize,
    full_catalog: bool,
    full_export: bool,
    #[serde(flatten)]
    options: sonic_rs::Value,
    selected_unity_objects: usize,
    skipped_unity_objects: usize,
    schema_version: u8,
    region: &'a str,
    platform: &'a str,
    complete: bool,
    input_files: usize,
    catalog_files: usize,
    unity_objects: usize,
    catalog_sha256: &'a str,
    cache_hits: usize,
    succeeded: usize,
    failed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing: Option<usize>,
    output_files: usize,
    output_bytes: usize,
    payloads: BTreeMap<&'a str, usize>,
    retained: bool,
}

/// The recorded options of an export that keeps every default.
const DEFAULT_OPTIONS: &str = r#"{
    "selection": {"providers": [], "unity_class_ids": [], "embedded_audio": true},
    "read_kinds": {"default": "auto", "classes": {}},
    "cri": {"acb": "decode", "usm": "decode"},
    "raw_bundles": null,
    "image": {"format": "png"},
    "audio": "wav",
    "video": "mkv",
    "media_backend": "cli"
}"#;

impl Export {
    /// Writes the files into `directory`, which exists and is empty.
    pub fn write(&self, directory: &Path) {
        let mut journal = Vec::new();
        for (index, resource) in self.resources.iter().enumerate() {
            let name = format!("{index:05}");
            if resource.errors.is_empty() {
                resource.write(&directory.join(&name));
            }
            journal.extend(sonic_rs::to_vec(&resource.report(name)).unwrap());
            journal.push(b'\n');
        }
        std::fs::write(directory.join("resources.jsonl"), journal).unwrap();
        let summary = sonic_rs::to_vec(&self.summary()).unwrap();
        std::fs::write(directory.join("summary.json"), summary).unwrap();
    }

    fn summary(&self) -> Summary<'_> {
        let resources = self.resources.len();
        let failed = self.resources.iter().filter(|r| !r.errors.is_empty());
        let failed = failed.count();
        let missing = self.resources.iter().filter(|r| r.missing).count();
        let objects = self.resources.iter().map(|r| r.objects).sum();
        let outputs: Vec<_> = self.resources.iter().flat_map(|r| &r.outputs).collect();
        let mut payloads = BTreeMap::new();
        for output in &outputs {
            *payloads.entry(output.kind.as_str()).or_default() += 1;
        }
        Summary {
            ffi_conversions: 0,
            media_fallbacks: 0,
            media_retries: 0,
            full_catalog: true,
            full_export: true,
            options: sonic_rs::from_str(DEFAULT_OPTIONS).unwrap(),
            selected_unity_objects: objects,
            skipped_unity_objects: 0,
            schema_version: 4,
            region: &self.region,
            platform: &self.platform,
            complete: failed == 0,
            input_files: resources,
            catalog_files: resources,
            unity_objects: objects,
            catalog_sha256: &self.catalog_sha256,
            cache_hits: 0,
            succeeded: resources - failed,
            failed,
            missing: (missing > 0).then_some(missing),
            output_files: outputs.len(),
            output_bytes: outputs.iter().map(|output| output.bytes.len()).sum(),
            payloads,
            retained: true,
        }
    }
}

impl Resource {
    fn write(&self, directory: &Path) {
        std::fs::create_dir(directory).unwrap();
        for output in &self.outputs {
            let file = directory.join(&output.path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, &output.bytes).unwrap();
        }
    }

    fn report(&self, output_directory: String) -> Report<'_> {
        Report {
            cache_hit: false,
            source: &self.source,
            output_directory,
            source_sha256: &self.source_sha256,
            objects: self.objects,
            selected_objects: self.objects,
            skipped_objects: 0,
            outputs: self.outputs.iter().map(Output::record).collect(),
            errors: &self.errors,
            missing: self.missing,
        }
    }
}

impl Output {
    fn record(&self) -> Record<'_> {
        Record {
            path: &self.path,
            kind: &self.kind,
            bytes: self.bytes.len(),
            sha256: sha256(&self.bytes),
            object: self.object.as_ref(),
        }
    }
}
